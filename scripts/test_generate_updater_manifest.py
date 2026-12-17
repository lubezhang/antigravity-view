#!/usr/bin/env python3
"""Unit tests for scripts/generate-updater-manifest.py."""

from __future__ import annotations

import base64
import importlib.util
import json
import tempfile
import unittest
from pathlib import Path

SCRIPT_PATH = Path(__file__).resolve().parent / "generate-updater-manifest.py"
SPEC = importlib.util.spec_from_file_location("generate_updater_manifest", SCRIPT_PATH)
assert SPEC and SPEC.loader
MOD = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(MOD)


def make_fake_minisig(tag: str) -> str:
    raw = (
        f"untrusted comment: signature from tauri secret key ({tag})\n"
        "RWQf6LRCGA9i53mlYecO4IzT51TGPpvWucNSCh1CBM0QTaLn73Y7GFO3\n"
        "trusted comment: timestamp:1700000000\n"
        "AAAAbbbbCCCCddddEEEEffffGGGGhhhhIIIIjjjjKKKKllllMMMMnnnnOOOOppppQQQQrrrrSSSSttttUUUUvvv==\n"
    ).encode("utf-8")
    return base64.b64encode(raw).decode("ascii")


class GenerateUpdaterManifestTests(unittest.TestCase):
    def test_generates_three_platform_manifest_and_strips_checksums(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            artifacts = {
                "AntigravityView-v0.8.0-macos-arm64.app.tar.gz": make_fake_minisig("mac-arm64"),
                "AntigravityView-v0.8.0-macos-x86_64.app.tar.gz": make_fake_minisig("mac-x86_64"),
                "AntigravityView-v0.8.0-windows-x64-setup.exe": make_fake_minisig("win-x64"),
            }
            for fname, sig in artifacts.items():
                (root / fname).write_bytes(b"X" * 2048)
                (root / f"{fname}.sig").write_text(sig + "\n", encoding="utf-8")

            notes_file = root / "RELEASE_NOTES.md"
            notes_file.write_text(
                "## Antigravity View v0.8.0\n\n"
                "**Release Date:** 2026-12-20\n\n"
                "### Features\n"
                "- **updater**: 支持应用内自动更新\n\n"
                "### Bug Fixes\n"
                "- **quota**: 修复配额刷新延迟\n\n"
                "### SHA-256 Checksums\n"
                "```text\nabc123  foo.dmg\n```\n\n"
                "### Installation\n"
                "Run install.sh\n",
                encoding="utf-8",
            )

            out_path = root / "latest.json"
            rc = MOD.main(
                [
                    "--version",
                    "v0.8.0",
                    "--repo",
                    "lubezhang/antigravity-view",
                    "--artifacts-dir",
                    str(root),
                    "--release-notes",
                    str(notes_file),
                    "--min-size-bytes",
                    "1024",
                    "--pub-date",
                    "2026-12-20T08:00:00Z",
                    "--out",
                    str(out_path),
                ]
            )
            self.assertEqual(rc, 0)
            payload = json.loads(out_path.read_text(encoding="utf-8"))
            self.assertEqual(payload["version"], "0.8.0")
            self.assertEqual(payload["pub_date"], "2026-12-20T08:00:00Z")
            self.assertIn("### Features", payload["notes"])
            self.assertIn("支持应用内自动更新", payload["notes"])
            self.assertNotIn("SHA-256", payload["notes"])
            self.assertNotIn("install.sh", payload["notes"])

            platforms = payload["platforms"]
            self.assertEqual(
                sorted(platforms.keys()),
                ["darwin-aarch64", "darwin-x86_64", "windows-x86_64"],
            )
            self.assertEqual(
                platforms["darwin-aarch64"]["url"],
                "https://github.com/lubezhang/antigravity-view/releases/download/v0.8.0/AntigravityView-v0.8.0-macos-arm64.app.tar.gz",
            )
            self.assertEqual(
                platforms["darwin-x86_64"]["url"],
                "https://github.com/lubezhang/antigravity-view/releases/download/v0.8.0/AntigravityView-v0.8.0-macos-x86_64.app.tar.gz",
            )
            self.assertEqual(
                platforms["windows-x86_64"]["url"],
                "https://github.com/lubezhang/antigravity-view/releases/download/v0.8.0/AntigravityView-v0.8.0-windows-x64-setup.exe",
            )

    def test_fails_when_required_platform_missing(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            fname = "AntigravityView-v0.8.0-macos-arm64.app.tar.gz"
            (root / fname).write_bytes(b"X" * 2048)
            (root / f"{fname}.sig").write_text(make_fake_minisig("mac-arm64"), encoding="utf-8")

            with self.assertRaises(ValueError) as ctx:
                MOD.build_manifest(
                    version="0.8.0",
                    repo="lubezhang/antigravity-view",
                    artifacts_dir=root,
                    release_notes_path=None,
                    required_platforms=["darwin-aarch64", "darwin-x86_64", "windows-x86_64"],
                    min_size_bytes=1024,
                )
            self.assertIn("darwin-x86_64", str(ctx.exception))
            self.assertIn("windows-x86_64", str(ctx.exception))

    def test_fails_when_signature_invalid_base64(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            fname = "AntigravityView-v0.8.0-windows-x64-setup.exe"
            (root / fname).write_bytes(b"X" * 2048)
            (root / f"{fname}.sig").write_text("!!!not-valid-base64!!!", encoding="utf-8")

            with self.assertRaises(ValueError):
                MOD.build_manifest(
                    version="0.8.0",
                    repo="lubezhang/antigravity-view",
                    artifacts_dir=root,
                    release_notes_path=None,
                    required_platforms=["windows-x86_64"],
                    min_size_bytes=1024,
                )


    def test_sync_version_updates_cargo_lock_workspace_crates_only(self) -> None:
        sync_path = Path(__file__).resolve().parent / "sync-version.py"
        sync_spec = importlib.util.spec_from_file_location("sync_version", sync_path)
        assert sync_spec and sync_spec.loader
        sync_mod = importlib.util.module_from_spec(sync_spec)
        sync_spec.loader.exec_module(sync_mod)

        sample_lock = (
            '[[package]]\nname = "antigravity-cli"\nversion = "0.6.0"\n\n'
            '[[package]]\nname = "antigravity-core"\nversion = "0.6.0"\n\n'
            '[[package]]\nname = "antigravity-services"\nversion = "0.6.0"\n\n'
            '[[package]]\nname = "antigravity-view"\nversion = "0.6.0"\n\n'
            '[[package]]\nname = "serde"\nversion = "1.0.230"\n'
        )
        updated, hits = sync_mod.sync_cargo_lock_text(sample_lock, "0.8.0")
        self.assertEqual(hits, 4)
        self.assertEqual(updated.count('version = "0.8.0"'), 4)
        self.assertIn('name = "serde"\nversion = "1.0.230"', updated)


if __name__ == "__main__":
    unittest.main()
