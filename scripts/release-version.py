#!/usr/bin/env python3
"""Semantic versioning, structured Release Notes, and CHANGELOG.md automation for Antigravity View."""

from __future__ import annotations

import argparse
import json
import re
import subprocess
import sys
from datetime import datetime, timezone
from pathlib import Path

SEMVER_TAG_RE = re.compile(r"^v(\d+)\.(\d+)\.(\d+)$")
CONVENTIONAL_RE = re.compile(r"^(?P<type>[a-zA-Z]+)(?:\((?P<scope>[^)]+)\))?(?P<bang>!)?:\s*(?P<desc>.+)$")


def run_git(*args: str) -> str:
    res = subprocess.run(["git", *args], capture_output=True, text=True, check=True)
    return res.stdout


def list_semver_tags() -> list[tuple[tuple[int, int, int], str]]:
    out = run_git("tag", "--list", "v*")
    tags: list[tuple[tuple[int, int, int], str]] = []
    for line in out.splitlines():
        name = line.strip()
        m = SEMVER_TAG_RE.match(name)
        if m:
            ver = (int(m.group(1)), int(m.group(2)), int(m.group(3)))
            tags.append((ver, name))
    tags.sort(key=lambda item: item[0])
    return tags


def read_commits(prev_tag: str | None) -> list[dict[str, str]]:
    rev_range = f"{prev_tag}..HEAD" if prev_tag else "HEAD"
    fmt = "%H%x1f%h%x1f%s%x1f%b%x1e"
    raw = run_git("log", rev_range, f"--format={fmt}")
    commits: list[dict[str, str]] = []
    for rec in raw.split("\x1e"):
        rec = rec.strip()
        if not rec:
            continue
        parts = rec.split("\x1f")
        if len(parts) < 3:
            continue
        full_sha = parts[0].strip()
        short_sha = parts[1].strip()
        subject = parts[2].strip()
        body = parts[3].strip() if len(parts) > 3 else ""
        if "[skip ci]" in subject.lower() or subject.lower().startswith("chore(release):"):
            continue
        commits.append({
            "sha": full_sha,
            "short_sha": short_sha,
            "subject": subject,
            "body": body,
        })
    return commits


def detect_auto_bump(commits: list[dict[str, str]]) -> str:
    bump = "patch"
    for c in commits:
        subj = c["subject"]
        body = c["body"]
        m = CONVENTIONAL_RE.match(subj)
        if "BREAKING CHANGE" in body or "BREAKING-CHANGE" in body or (m and m.group("bang")):
            return "major"
        if m and m.group("type").lower() == "feat":
            bump = "minor"
    return bump


def apply_bump(base: tuple[int, int, int], bump: str) -> tuple[int, int, int]:
    major, minor, patch = base
    if bump == "major":
        return (major + 1, 0, 0)
    if bump == "minor":
        return (major, minor + 1, 0)
    return (major, minor, patch + 1)


def cmd_next_version(args: argparse.Namespace) -> int:
    tags = list_semver_tags()
    existing_names = {t[1] for t in tags}
    prev_ver, prev_tag = tags[-1] if tags else (None, "")
    commits = read_commits(prev_tag or None)

    if args.custom_version:
        cleaned = args.custom_version.strip().lstrip("v")
        if not re.match(r"^\d+\.\d+\.\d+$", cleaned):
            print(f"Invalid custom version '{args.custom_version}', expected X.Y.Z", file=sys.stderr)
            return 2
        next_ver = tuple(int(p) for p in cleaned.split("."))  # type: ignore[assignment]
        chosen_bump = "custom"
    elif prev_ver is None:
        next_ver = (0, 6, 0)
        chosen_bump = "initial"
    else:
        chosen_bump = detect_auto_bump(commits) if args.bump == "auto" else args.bump
        next_ver = apply_bump(prev_ver, chosen_bump)

    while f"v{next_ver[0]}.{next_ver[1]}.{next_ver[2]}" in existing_names:
        next_ver = (next_ver[0], next_ver[1], next_ver[2] + 1)

    version_str = f"{next_ver[0]}.{next_ver[1]}.{next_ver[2]}"
    tag_str = f"v{version_str}"

    payload = {
        "version": version_str,
        "tag": tag_str,
        "prev_tag": prev_tag,
        "bump": chosen_bump,
        "commit_count": len(commits),
    }

    if args.github_output:
        with open(args.github_output, "a", encoding="utf-8") as fh:
            for k, v in payload.items():
                fh.write(f"{k}={v}\n")

    print(json.dumps(payload, ensure_ascii=False))
    return 0


def format_commit_sections(commits: list[dict[str, str]], repo: str) -> str:
    buckets: dict[str, list[str]] = {
        "breaking": [],
        "feat": [],
        "fix": [],
        "perf": [],
        "docs": [],
        "other": [],
    }

    for c in commits:
        subj = c["subject"]
        body = c["body"]
        sha = c["sha"]
        short_sha = c["short_sha"]
        sha_ref = f"[`{short_sha}`](https://github.com/{repo}/commit/{sha})" if repo else f"`{short_sha}`"

        m = CONVENTIONAL_RE.match(subj)
        if m:
            ctype = m.group("type").lower()
            scope = m.group("scope")
            desc = m.group("desc").strip()
            prefix = f"**{scope}**: " if scope else ""
            bullet = f"- {prefix}{desc} ({sha_ref})"
            is_breaking = bool(m.group("bang")) or ("BREAKING CHANGE" in body) or ("BREAKING-CHANGE" in body)
            if is_breaking:
                buckets["breaking"].append(bullet)
            elif ctype == "feat":
                buckets["feat"].append(bullet)
            elif ctype == "fix":
                buckets["fix"].append(bullet)
            elif ctype in ("perf", "refactor"):
                buckets["perf"].append(bullet)
            elif ctype in ("docs", "chore", "ci", "build", "test", "style"):
                buckets["docs"].append(bullet)
            else:
                buckets["other"].append(bullet)
        else:
            buckets["other"].append(f"- {subj} ({sha_ref})")

    titles = [
        ("breaking", "Breaking Changes"),
        ("feat", "Features"),
        ("fix", "Bug Fixes"),
        ("perf", "Performance & Refactoring"),
        ("docs", "Documentation, CI & Chores"),
        ("other", "Other Changes"),
    ]

    parts: list[str] = []
    for key, title in titles:
        items = buckets[key]
        if items:
            parts.append(f"### {title}\n\n" + "\n".join(items))

    if not parts:
        parts.append("### Maintenance\n\n- Automated release build from `main`.")

    return "\n\n".join(parts)


def cmd_render_notes(args: argparse.Namespace) -> int:
    version = args.version.strip().lstrip("v")
    tag = f"v{version}"
    prev_tag = args.prev_tag.strip() if args.prev_tag else ""
    repo = args.repo.strip() if args.repo else ""
    commits = read_commits(prev_tag or None)
    body_sections = format_commit_sections(commits, repo)

    lines: list[str] = [body_sections]

    if repo and prev_tag:
        lines.append(f"**Full Changelog**: https://github.com/{repo}/compare/{prev_tag}...{tag}")

    if args.sha256_file and Path(args.sha256_file).exists():
        checksums = Path(args.sha256_file).read_text(encoding="utf-8").strip()
        if checksums:
            lines.append(f"### SHA-256 Checksums\n\n```text\n{checksums}\n```")

    install_repo = repo or "lubezhang/antigravity-view"
    lines.append(
        "### Installation\n\n"
        "#### macOS (14.0+ / Apple Silicon & Intel)\n\n"
        "**Option 1: One-Line Terminal Install (Recommended — No Gatekeeper Prompt)**\n\n"
        "```bash\n"
        f"curl -fsSL https://raw.githubusercontent.com/{install_repo}/main/scripts/install.sh | bash -s -- --version {tag}\n"
        "```\n\n"
        "**Option 2: Manual Download (`.dmg` / `.zip`)**\n\n"
        "1. Download the `.dmg` or `.zip` asset below and drag **Antigravity View.app** into `/Applications`.\n"
        "2. Because CI builds are ad-hoc signed (not Apple-notarized), macOS Gatekeeper may display `\"Antigravity View.app\" Not Opened` on first launch. Allow it using either method:\n"
        "   - **Terminal**:\n"
        "     ```bash\n"
        '     xattr -dr com.apple.quarantine "/Applications/Antigravity View.app"\n'
        "     ```\n"
        "   - **System Settings (GUI)**: Click **Done** on the alert → open **System Settings → Privacy & Security** → scroll to **Security** → click **Open Anyway**.\n\n"
        "#### Windows (10 / 11 · x64)\n\n"
        "1. Download `AntigravityView-v" + version + "-windows-x64-setup.exe` (NSIS installer, recommended) or `AntigravityView-v" + version + "-windows-x64.msi` below and run it.\n"
        "2. Because CI builds are unsigned, Windows SmartScreen may show **Windows protected your PC** on first run — click **More info** → **Run anyway**.\n"
        "3. Standalone CLI sidecar binary is also attached as `antigravity-view-cli-v" + version + "-windows-x64.zip`."
    )

    content = "\n\n".join(lines) + "\n"
    if args.out:
        Path(args.out).write_text(content, encoding="utf-8")
    else:
        print(content, end="")
    return 0


def cmd_update_changelog(args: argparse.Namespace) -> int:
    version = args.version.strip().lstrip("v")
    tag = f"v{version}"
    prev_tag = args.prev_tag.strip() if args.prev_tag else ""
    repo = args.repo.strip() if args.repo else ""
    changelog_path = Path(args.changelog)
    today = datetime.now(timezone.utc).strftime("%Y-%m-%d")

    commits = read_commits(prev_tag or None)
    body_sections = format_commit_sections(commits, repo)

    header_link = f"[{tag}](https://github.com/{repo}/releases/tag/{tag})" if repo else f"[{tag}]"
    entry_lines = [f"## {header_link} - {today}", "", body_sections]
    if repo and prev_tag:
        entry_lines.extend(["", f"**Full Changelog**: [{prev_tag}...{tag}](https://github.com/{repo}/compare/{prev_tag}...{tag})"])
    new_entry = "\n".join(entry_lines).strip() + "\n"

    preamble = (
        "# Changelog\n\n"
        "All notable changes to **Antigravity View** are documented in this file.\n"
        "Versions and release notes are automatically maintained by GitHub Actions on pushes to `main`.\n"
    )

    if changelog_path.exists():
        existing = changelog_path.read_text(encoding="utf-8")
        if f"## [{tag}]" in existing:
            print(f"CHANGELOG.md already contains {tag}, skipping.")
            return 0
        # Insert before the first `## ` heading if present
        idx = existing.find("\n## ")
        if idx != -1:
            updated = existing[: idx + 1] + "\n" + new_entry + "\n" + existing[idx + 1 :].lstrip("\n")
        else:
            updated = existing.rstrip() + "\n\n" + new_entry
    else:
        updated = preamble + "\n" + new_entry

    changelog_path.write_text(updated, encoding="utf-8")
    print(f"Updated {changelog_path} with {tag}")
    return 0


def main() -> int:
    parser = argparse.ArgumentParser(description="Antigravity View release automation helper")
    sub = parser.add_subparsers(dest="cmd", required=True)

    p_ver = sub.add_parser("next-version", help="Calculate next semantic version from git tags & commits")
    p_ver.add_argument("--bump", choices=["auto", "patch", "minor", "major"], default="auto")
    p_ver.add_argument("--custom-version", default="")
    p_ver.add_argument("--github-output", default="")
    p_ver.set_defaults(func=cmd_next_version)

    p_notes = sub.add_parser("render-notes", help="Render structured GitHub Release notes")
    p_notes.add_argument("--version", required=True)
    p_notes.add_argument("--prev-tag", default="")
    p_notes.add_argument("--repo", default="")
    p_notes.add_argument("--sha256-file", default="")
    p_notes.add_argument("--out", default="")
    p_notes.set_defaults(func=cmd_render_notes)

    p_cl = sub.add_parser("update-changelog", help="Prepend release section to CHANGELOG.md")
    p_cl.add_argument("--version", required=True)
    p_cl.add_argument("--prev-tag", default="")
    p_cl.add_argument("--repo", default="")
    p_cl.add_argument("--changelog", default="CHANGELOG.md")
    p_cl.set_defaults(func=cmd_update_changelog)

    args = parser.parse_args()
    return args.func(args)


if __name__ == "__main__":
    sys.exit(main())
