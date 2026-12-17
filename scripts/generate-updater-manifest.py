#!/usr/bin/env python3
"""Generate and validate Tauri v2 static updater manifest (`latest.json`) from multi-platform CI artifacts."""

from __future__ import annotations

import argparse
import base64
import json
import re
import sys
from datetime import datetime, timezone
from pathlib import Path

DEFAULT_REPO = "lubezhang/antigravity-view"
DEFAULT_REQUIRED_PLATFORMS = "darwin-aarch64,darwin-x86_64,windows-x86_64"
DEFAULT_MIN_SIZE_BYTES = 1024 * 1024  # 1 MiB

SEMVER_RE = re.compile(r"^\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?(?:\+[0-9A-Za-z.-]+)?$")

# Tauri v2 updater target key -> release artifact filename template
PLATFORM_ARTIFACT_TEMPLATES: dict[str, str] = {
    "darwin-aarch64": "AntigravityView-v{version}-macos-arm64.app.tar.gz",
    "darwin-x86_64": "AntigravityView-v{version}-macos-x86_64.app.tar.gz",
    "windows-x86_64": "AntigravityView-v{version}-windows-x64-setup.exe",
    "windows-aarch64": "AntigravityView-v{version}-windows-arm64-setup.exe",
}

CUTOFF_HEADING_RE = re.compile(
    r"^\s*#{2,3}\s+(?:SHA-?256|Checksums|Installation|Install|Downloads|Assets|校验|安装)\b",
    re.IGNORECASE,
)


def validate_signature_text(sig_text: str, sig_path: Path) -> str:
    """Validate that a Tauri `.sig` file contains non-empty, base64-encoded minisign data."""
    cleaned = sig_text.strip()
    if not cleaned:
        raise ValueError(f"Empty signature file: {sig_path}")
    try:
        decoded = base64.b64decode(cleaned, validate=True)
    except Exception as exc:  # noqa: BLE001
        raise ValueError(f"Signature file {sig_path} is not valid base64: {exc}") from exc

    decoded_text = decoded.decode("utf-8", errors="replace")
    if "untrusted comment:" not in decoded_text.lower() and len(decoded) < 64:
        raise ValueError(f"Decoded signature in {sig_path} does not look like a valid minisign payload")
    return cleaned


def extract_concise_release_notes(raw_markdown: str, version: str) -> str:
    """Extract concise Markdown changelog suitable for the in-app update dialog."""
    lines = raw_markdown.splitlines()
    kept: list[str] = []
    for line in lines:
        if CUTOFF_HEADING_RE.match(line):
            break
        # Drop top-level release banner or horizontal rules that duplicate dialog header
        stripped = line.strip()
        if not kept and (
            stripped.startswith("# ")
            or stripped.startswith("## Antigravity View")
            or stripped.startswith("**Release Date:**")
            or stripped.startswith("**Full Changelog:**")
            or stripped == "---"
            or stripped == ""
        ):
            continue
        kept.append(line)

    # Trim trailing blank lines and dividers
    while kept and kept[-1].strip() in ("", "---"):
        kept.pop()

    notes = "\n".join(kept).strip()
    if not notes:
        notes = f"Antigravity View v{version} 现已发布，包含功能改进与问题修复。"
    return notes


def build_manifest(
    *,
    version: str,
    repo: str,
    artifacts_dir: Path,
    release_notes_path: Path | None,
    required_platforms: list[str],
    pub_date: str | None = None,
    min_size_bytes: int = DEFAULT_MIN_SIZE_BYTES,
) -> dict[str, object]:
    clean_version = version.strip().lstrip("v")
    if not SEMVER_RE.match(clean_version):
        raise ValueError(f"Invalid semantic version: {version!r}")

    clean_repo = repo.strip().strip("/")
    if "/" not in clean_repo:
        raise ValueError(f"Invalid GitHub repository slug: {repo!r}")

    tag = f"v{clean_version}"
    download_base = f"https://github.com/{clean_repo}/releases/download/{tag}"
    platforms: dict[str, dict[str, str]] = {}

    for target_key, template in PLATFORM_ARTIFACT_TEMPLATES.items():
        filename = template.format(version=clean_version)
        artifact_path = artifacts_dir / filename
        sig_path = artifacts_dir / f"{filename}.sig"

        if not artifact_path.exists():
            continue

        size = artifact_path.stat().st_size
        if size < min_size_bytes:
            raise ValueError(
                f"Artifact {artifact_path} is unexpectedly small ({size} bytes < {min_size_bytes} bytes)"
            )
        if not sig_path.exists():
            raise ValueError(f"Missing signature file for artifact: {sig_path}")

        signature = validate_signature_text(sig_path.read_text(encoding="utf-8"), sig_path)
        platforms[target_key] = {
            "signature": signature,
            "url": f"{download_base}/{filename}",
        }

    missing = [p for p in required_platforms if p not in platforms]
    if missing:
        found = ", ".join(sorted(platforms.keys())) or "(none)"
        raise ValueError(
            f"Missing required updater platforms: {', '.join(missing)} (found: {found})"
        )

    if release_notes_path and release_notes_path.exists():
        raw_notes = release_notes_path.read_text(encoding="utf-8")
        notes = extract_concise_release_notes(raw_notes, clean_version)
    else:
        notes = f"Antigravity View v{clean_version} 现已发布，包含功能改进与问题修复。"

    timestamp = pub_date or datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")

    return {
        "version": clean_version,
        "notes": notes,
        "pub_date": timestamp,
        "platforms": platforms,
    }


def parse_args(argv: list[str] | None = None) -> argparse.Namespace:
    parser = argparse.ArgumentParser(
        description="Generate and validate Tauri v2 updater latest.json from CI release artifacts."
    )
    parser.add_argument("--version", required=True, help="Release SemVer (e.g. 0.8.0 or v0.8.0)")
    parser.add_argument("--repo", default=DEFAULT_REPO, help="GitHub repository owner/name")
    parser.add_argument(
        "--artifacts-dir",
        required=True,
        type=Path,
        help="Directory containing packaged updater artifacts and .sig files",
    )
    parser.add_argument(
        "--release-notes",
        type=Path,
        default=None,
        help="Path to RELEASE_NOTES.md for concise changelog extraction",
    )
    parser.add_argument(
        "--required-platforms",
        default=DEFAULT_REQUIRED_PLATFORMS,
        help="Comma-separated required Tauri platform keys",
    )
    parser.add_argument(
        "--pub-date",
        default=None,
        help="Optional RFC 3339 UTC timestamp override (default: now)",
    )
    parser.add_argument(
        "--min-size-bytes",
        type=int,
        default=DEFAULT_MIN_SIZE_BYTES,
        help="Minimum expected artifact size in bytes (default: 1 MiB)",
    )
    parser.add_argument(
        "--out",
        required=True,
        type=Path,
        help="Output path for generated latest.json",
    )
    return parser.parse_args(argv)


def main(argv: list[str] | None = None) -> int:
    args = parse_args(argv)
    required = [p.strip() for p in args.required_platforms.split(",") if p.strip()]
    try:
        manifest = build_manifest(
            version=args.version,
            repo=args.repo,
            artifacts_dir=args.artifacts_dir,
            release_notes_path=args.release_notes,
            required_platforms=required,
            pub_date=args.pub_date,
            min_size_bytes=args.min_size_bytes,
        )
    except Exception as exc:  # noqa: BLE001
        print(f"ERROR: {exc}", file=sys.stderr)
        return 1

    args.out.parent.mkdir(parents=True, exist_ok=True)
    args.out.write_text(
        json.dumps(manifest, indent=2, ensure_ascii=False) + "\n",
        encoding="utf-8",
    )

    platforms = manifest["platforms"]
    assert isinstance(platforms, dict)
    print(f"==> Generated updater manifest: {args.out} (version={manifest['version']})")
    for key, entry in platforms.items():
        print(f"    - {key}: {entry['url']} (sig={len(entry['signature'])} chars)")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
