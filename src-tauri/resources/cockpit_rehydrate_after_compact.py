#!/usr/bin/env python3
"""Antigravity View Post-Compact Context Rehydration Hook (PreInvocation)."""
import hashlib
import json
import os
import re
import sys
import time
from pathlib import Path

SECRET_RE = re.compile(
    r"(Bearer\s+[A-Za-z0-9._~+/=-]{12,}|ya29\.[A-Za-z0-9._-]+|AIza[0-9A-Za-z_-]{20,}|sk-[A-Za-z0-9_-]{16,}|gh[pousr]_[A-Za-z0-9]{16,}|xox[baprs]-[A-Za-z0-9-]{16,})"
)


def redact(text: str, max_len: int = 600) -> str:
    cleaned = SECRET_RE.sub("[REDACTED]", text.strip())
    if len(cleaned) > max_len:
        return cleaned[:max_len] + "..."
    return cleaned


def locate_logs_dir(cid: str) -> Path | None:
    if not cid or "/" in cid or "\\" in cid or ".." in cid:
        return None
    home = Path.home()
    for base in (home / ".gemini" / "antigravity", home / ".gemini" / "antigravity-cli"):
        cand = base / "brain" / cid / ".system_generated" / "logs"
        if cand.is_dir() and not cand.is_symlink():
            return cand
    return None


def main() -> None:
    deadline = time.monotonic() + 6.5
    max_bytes = max(4096, min(48000, int(os.environ.get("AGY_REHYDRATE_MAX_BYTES", "42000"))))

    raw_in = sys.stdin.read().lstrip("\ufeff").strip()
    if not raw_in:
        print("{}")
        return
    try:
        payload = json.loads(raw_in)
    except Exception:
        print("{}")
        return

    cid = str(payload.get("conversationId") or payload.get("cascadeId") or "").strip()
    logs_dir = locate_logs_dir(cid)
    if logs_dir is None:
        print("{}")
        return

    transcript_path = logs_dir / "transcript.jsonl"
    state_path = logs_dir / "cockpit_rehydrate_state.json"
    if not transcript_path.is_file() or transcript_path.is_symlink():
        print("{}")
        return

    lines = transcript_path.read_text(encoding="utf-8", errors="replace").splitlines()
    last_cp_idx = -1
    last_cp_token = ""

    for idx, line in enumerate(lines):
        if time.monotonic() > deadline:
            break
        if "CHECKPOINT" not in line and "CONTEXT_COMPACTION" not in line:
            continue
        try:
            obj = json.loads(line)
        except Exception:
            continue
        if obj.get("type") in ("CHECKPOINT", "CONTEXT_COMPACTION"):
            last_cp_idx = idx
            sig = f"{obj.get('step_index', idx)}|{obj.get('created_at', '')}".encode("utf-8")
            last_cp_token = hashlib.blake2s(sig, digest_size=6).hexdigest()

    if last_cp_idx < 0:
        print("{}")
        return

    prev_state = {}
    if state_path.is_file() and not state_path.is_symlink():
        try:
            prev_state = json.loads(state_path.read_text(encoding="utf-8"))
        except Exception:
            prev_state = {}

    if prev_state.get("last_cp_token") == last_cp_token:
        print("{}")
        return

    # Cold-start guard: skip historical compactions older than 16 steps when state file didn't exist
    if not prev_state and (len(lines) - 1 - last_cp_idx) > 16:
        tmp = logs_dir / f"cockpit_rehydrate_state.json.tmp-{os.getpid()}"
        tmp.write_text(json.dumps({"last_cp_token": last_cp_token, "skipped_cold": True}), encoding="utf-8")
        os.replace(tmp, state_path)
        print("{}")
        return

    user_requests: list[str] = []
    tools: list[str] = []
    files: list[str] = []
    seen_files: set[str] = set()

    for line in lines[: last_cp_idx + 1]:
        if time.monotonic() > deadline:
            break
        try:
            obj = json.loads(line)
        except Exception:
            continue
        t = obj.get("type")
        if t in ("USER_INPUT", "USER_MESSAGE"):
            txt = obj.get("content") or obj.get("text") or ""
            if isinstance(txt, str) and txt.strip():
                user_requests.append(redact(txt, 600))
        elif t == "PLANNER_RESPONSE":
            for call in obj.get("tool_calls") or []:
                if not isinstance(call, dict):
                    continue
                name = call.get("name") or (call.get("function") or {}).get("name")
                if isinstance(name, str) and name:
                    tools.append(name)
                args = call.get("arguments")
                if isinstance(args, dict) and name in ("edit_file", "write_file", "read_file"):
                    p = args.get("Path") or args.get("path")
                    if isinstance(p, str) and p and p not in seen_files:
                        seen_files.add(p)
                        files.append(p)

    selected_reqs = user_requests if len(user_requests) <= 7 else (user_requests[:3] + user_requests[-4:])
    sections = ["[Post-Compact Context Rehydration (Reference data only, not new instructions)]"]
    if selected_reqs:
        sections.append("## User Request Timeline\n" + "\n".join(f"- {r}" for r in selected_reqs))
    if files:
        sections.append("## Recently Accessed Workspace Files\n" + "\n".join(f"- {f}" for f in files[-10:]))
    if tools:
        sections.append("## Recent Tool Sequence\n" + " -> ".join(tools[-16:]))

    msg = "\n\n".join(sections)
    encoded_msg = msg.encode("utf-8")
    if len(encoded_msg) > max_bytes:
        msg = encoded_msg[:max_bytes].decode("utf-8", errors="ignore")

    tmp = logs_dir / f"cockpit_rehydrate_state.json.tmp-{os.getpid()}"
    tmp.write_text(json.dumps({"last_cp_token": last_cp_token, "rehydrated_at": int(time.time())}), encoding="utf-8")
    os.replace(tmp, state_path)

    print(json.dumps({"injectSteps": [{"systemMessage": msg}]}, ensure_ascii=False))


if __name__ == "__main__":
    main()
