#!/usr/bin/env python3
"""Synchronize semantic version across package.json, src-tauri/tauri.conf.json, src-tauri/Cargo.toml, and src-tauri/Cargo.lock."""

import json
import re
import sys
from pathlib import Path

WORKSPACE_CRATES = (
    "antigravity-cli",
    "antigravity-core",
    "antigravity-services",
    "antigravity-view",
)


def sync_cargo_lock_text(lock_text: str, version: str) -> tuple[str, int]:
    """Update version fields only for internal workspace crates in Cargo.lock."""
    updated = lock_text
    total_hits = 0
    for crate_name in WORKSPACE_CRATES:
        pattern = rf'(\[\[package\]\]\s*\nname\s*=\s*"{re.escape(crate_name)}"\s*\nversion\s*=\s*")[^"]+(")'
        updated, count = re.subn(pattern, rf"\g<1>{version}\g<2>", updated, count=1)
        total_hits += count
    return updated, total_hits


def main() -> int:
    if len(sys.argv) < 2:
        print("Usage: sync-version.py <version>", file=sys.stderr)
        return 2

    version = sys.argv[1].strip().lstrip("v")
    if not re.fullmatch(r"\d+\.\d+\.\d+(?:[-+][0-9A-Za-z.-]+)?", version):
        print(f"Invalid semantic version: {version}", file=sys.stderr)
        return 2

    root = Path(__file__).resolve().parent.parent

    # 1. package.json
    pkg_path = root / "package.json"
    pkg = json.loads(pkg_path.read_text(encoding="utf-8"))
    pkg["version"] = version
    pkg_path.write_text(json.dumps(pkg, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")

    # 2. src-tauri/tauri.conf.json
    conf_path = root / "src-tauri" / "tauri.conf.json"
    conf = json.loads(conf_path.read_text(encoding="utf-8"))
    conf["version"] = version
    conf_path.write_text(json.dumps(conf, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")

    # 3. src-tauri/Cargo.toml ([workspace.package] version)
    cargo_path = root / "src-tauri" / "Cargo.toml"
    cargo_text = cargo_path.read_text(encoding="utf-8")
    updated_cargo, count = re.subn(
        r'(\[workspace\.package\][^\[]*?\bversion\s*=\s*")[^"]+(")',
        rf"\g<1>{version}\g<2>",
        cargo_text,
        count=1,
        flags=re.DOTALL,
    )
    if count != 1:
        print("Failed to locate [workspace.package] version in src-tauri/Cargo.toml", file=sys.stderr)
        return 1
    cargo_path.write_text(updated_cargo, encoding="utf-8")

    # 4. src-tauri/Cargo.lock (internal workspace packages only)
    lock_path = root / "src-tauri" / "Cargo.lock"
    if lock_path.exists():
        lock_text = lock_path.read_text(encoding="utf-8")
        updated_lock, lock_hits = sync_cargo_lock_text(lock_text, version)
        if lock_hits != len(WORKSPACE_CRATES):
            print(
                f"Warning: updated {lock_hits}/{len(WORKSPACE_CRATES)} workspace crates in src-tauri/Cargo.lock",
                file=sys.stderr,
            )
        lock_path.write_text(updated_lock, encoding="utf-8")

    print(f"Synchronized version to {version}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
