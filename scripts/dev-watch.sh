#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "$0")/.." && pwd)"
exec python3 - "$ROOT_DIR" "$@" <<'PY'
import argparse
import os
import shutil
import signal
import subprocess
import sys
import time
from datetime import datetime
from pathlib import Path

ROOT = Path(sys.argv[1]).resolve()
DEV_APP_DIR = ROOT / "build" / "Antigravity View Dev.app"
CONTENTS_DIR = DEV_APP_DIR / "Contents"
MACOS_DIR = CONTENTS_DIR / "MacOS"
RES_DIR = CONTENTS_DIR / "Resources"
DEV_EXE = MACOS_DIR / "AntigravityView"

INFO_PLIST = """<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleDevelopmentRegion</key>
    <string>zh_CN</string>
    <key>CFBundleDisplayName</key>
    <string>Antigravity View Dev</string>
    <key>CFBundleExecutable</key>
    <string>AntigravityView</string>
    <key>CFBundleIconFile</key>
    <string>AppIcon</string>
    <key>CFBundleIdentifier</key>
    <string>com.antigravity.view</string>
    <key>CFBundleInfoDictionaryVersion</key>
    <string>6.0</string>
    <key>CFBundleName</key>
    <string>Antigravity View Dev</string>
    <key>CFBundlePackageType</key>
    <string>APPL</string>
    <key>CFBundleShortVersionString</key>
    <string>1.0.0-dev</string>
    <key>CFBundleVersion</key>
    <string>1</string>
    <key>LSMinimumSystemVersion</key>
    <string>14.0</string>
    <key>NSHighResolutionCapable</key>
    <true/>
    <key>CFBundleURLTypes</key>
    <array>
        <dict>
            <key>CFBundleURLName</key>
            <string>com.antigravity.view.deeplink</string>
            <key>CFBundleURLSchemes</key>
            <array>
                <string>antigravity-view</string>
            </array>
        </dict>
    </array>
</dict>
</plist>
"""


def ts() -> str:
    return datetime.now().strftime("%H:%M:%S")


def log(msg: str) -> None:
    print(f"[{ts()}] {msg}", flush=True)


def parse_args() -> argparse.Namespace:
    parser = argparse.ArgumentParser(
        prog="scripts/dev-watch.sh",
        description="Antigravity View 开发期极速热重载工具（Debug 增量编译 + 自动重启 + 记忆页面与窗口位置）",
    )
    parser.add_argument(
        "--no-activate",
        action="store_true",
        help="重载时不激活/不抢占当前编辑器焦点",
    )
    parser.add_argument(
        "--data-dir",
        default=None,
        help="指定隔离的数据目录（透传为 ANTIGRAVITY_VIEW_DATA_DIR）",
    )
    parser.add_argument(
        "--once",
        action="store_true",
        help="仅执行一次编译、增量打包并启动 Dev App，随后退出脚本",
    )
    return parser.parse_args(sys.argv[2:])


def snapshot_sources() -> dict[str, tuple[int, int]]:
    snap: dict[str, tuple[int, int]] = {}
    pkg = ROOT / "Package.swift"
    if pkg.exists():
        st = pkg.stat()
        snap["Package.swift"] = (st.st_mtime_ns, st.st_size)

    icns = ROOT / "Assets" / "AppIcon.icns"
    if icns.exists():
        st = icns.stat()
        snap["Assets/AppIcon.icns"] = (st.st_mtime_ns, st.st_size)

    src_dir = ROOT / "Sources"
    if src_dir.exists():
        for dirpath, dirnames, filenames in os.walk(src_dir):
            dirnames[:] = [d for d in dirnames if not d.startswith(".") and d != "__pycache__"]
            for name in filenames:
                if name.startswith(".") or name == ".DS_Store" or name.endswith((".swp", ".tmp", "~")):
                    continue
                p = Path(dirpath) / name
                try:
                    st = p.stat()
                except OSError:
                    continue
                rel = str(p.relative_to(ROOT))
                snap[rel] = (st.st_mtime_ns, st.st_size)
    return snap


def diff_snapshots(old: dict[str, tuple[int, int]], new: dict[str, tuple[int, int]]) -> list[str]:
    changed: list[str] = []
    for k, v in new.items():
        if old.get(k) != v:
            changed.append(k)
    for k in old:
        if k not in new:
            changed.append(f"{k} (已删除)")
    changed.sort()
    return changed


def resolve_debug_bin_dir() -> Path:
    res = subprocess.run(
        ["swift", "build", "-c", "debug", "--show-bin-path"],
        cwd=ROOT,
        capture_output=True,
        text=True,
        check=True,
    )
    return Path(res.stdout.strip())


def ensure_app_skeleton() -> bool:
    created = False
    plist_path = CONTENTS_DIR / "Info.plist"
    MACOS_DIR.mkdir(parents=True, exist_ok=True)
    RES_DIR.mkdir(parents=True, exist_ok=True)
    if not DEV_APP_DIR.exists() or not plist_path.exists() or plist_path.read_text(encoding="utf-8") != INFO_PLIST:
        plist_path.write_text(INFO_PLIST, encoding="utf-8")
        created = True
    return created


def sync_dev_bundle(bin_dir: Path, sync_resources: bool) -> bool:
    skeleton_created = ensure_app_skeleton()
    src_exe = bin_dir / "AntigravityView"
    if not src_exe.exists():
        raise FileNotFoundError(f"未找到 Debug 可执行文件: {src_exe}")

    need_copy_exe = not DEV_EXE.exists()
    if not need_copy_exe:
        st_src = src_exe.stat()
        st_dst = DEV_EXE.stat()
        if st_src.st_size != st_dst.st_size or st_src.st_mtime_ns != st_dst.st_mtime_ns:
            need_copy_exe = True

    if need_copy_exe:
        shutil.copy2(src_exe, DEV_EXE)
        os.chmod(DEV_EXE, 0o755)
        subprocess.run(
            ["codesign", "--force", "--sign", "-", str(DEV_EXE)],
            capture_output=True,
            check=True,
        )

    icon_updated = False
    src_icns = ROOT / "Assets" / "AppIcon.icns"
    dst_icns = RES_DIR / "AppIcon.icns"
    if src_icns.exists():
        need_icns = not dst_icns.exists()
        if not need_icns:
            st_s = src_icns.stat()
            st_d = dst_icns.stat()
            if st_s.st_size != st_d.st_size or st_s.st_mtime_ns != st_d.st_mtime_ns:
                need_icns = True
        if need_icns:
            shutil.copy2(src_icns, dst_icns)
            icon_updated = True

    need_bundles = sync_resources or skeleton_created
    for bundle in bin_dir.glob("*.bundle"):
        if bundle.is_dir():
            dst_bundle = RES_DIR / bundle.name
            if need_bundles or not dst_bundle.exists():
                if dst_bundle.exists():
                    shutil.rmtree(dst_bundle)
                shutil.copytree(bundle, dst_bundle)

    if skeleton_created or icon_updated:
        subprocess.run(
            ["codesign", "--force", "--deep", "--sign", "-", str(DEV_APP_DIR)],
            capture_output=True,
            check=True,
        )
        os.utime(DEV_APP_DIR, None)

    return need_copy_exe


def cleanup_orphan_dev_processes() -> None:
    res = subprocess.run(["pgrep", "-f", str(DEV_EXE)], capture_output=True, text=True)
    if res.returncode != 0:
        return
    pids = [int(line.strip()) for line in res.stdout.splitlines() if line.strip().isdigit()]
    for pid in pids:
        if pid == os.getpid():
            continue
        try:
            os.kill(pid, signal.SIGTERM)
        except ProcessLookupError:
            pass
    deadline = time.monotonic() + 1.2
    while time.monotonic() < deadline:
        alive = False
        for pid in pids:
            try:
                os.kill(pid, 0)
                alive = True
            except ProcessLookupError:
                pass
        if not alive:
            return
        time.sleep(0.05)
    for pid in pids:
        try:
            os.kill(pid, signal.SIGKILL)
        except ProcessLookupError:
            pass


def stop_proc(proc: subprocess.Popen[bytes] | None) -> None:
    if proc is None or proc.poll() is not None:
        return
    try:
        proc.terminate()
    except OSError:
        return
    try:
        proc.wait(timeout=1.2)
    except subprocess.TimeoutExpired:
        try:
            proc.kill()
            proc.wait(timeout=0.5)
        except OSError:
            pass


def start_dev_app(args: argparse.Namespace, detach: bool = False) -> subprocess.Popen[bytes]:
    env = os.environ.copy()
    env["ANTIGRAVITY_VIEW_DEV_RELOAD"] = "1"
    if args.no_activate:
        env["ANTIGRAVITY_VIEW_DEV_NO_ACTIVATE"] = "1"
    if args.data_dir:
        env["ANTIGRAVITY_VIEW_DATA_DIR"] = args.data_dir

    kwargs: dict[str, object] = {
        "cwd": str(ROOT),
        "env": env,
    }
    if detach:
        devnull = open(os.devnull, "rb")
        devnull_out = open(os.devnull, "ab")
        kwargs["stdin"] = devnull
        kwargs["stdout"] = devnull_out
        kwargs["stderr"] = devnull_out
        kwargs["start_new_session"] = True

    proc = subprocess.Popen([str(DEV_EXE)], **kwargs)  # type: ignore[arg-type]
    return proc


def build_debug_app() -> tuple[bool, float]:
    t0 = time.monotonic()
    res = subprocess.run(
        ["swift", "build", "-c", "debug", "--product", "AntigravityView"],
        cwd=ROOT,
    )
    elapsed = time.monotonic() - t0
    return (res.returncode == 0, elapsed)


def main() -> int:
    args = parse_args()
    stop_requested = False

    def handle_signal(signum: int, _frame: object) -> None:
        nonlocal stop_requested
        stop_requested = True

    signal.signal(signal.SIGINT, handle_signal)
    signal.signal(signal.SIGTERM, handle_signal)

    log("正在准备 Debug 构建环境...")
    bin_dir = resolve_debug_bin_dir()

    if not args.once:
        cleanup_orphan_dev_processes()

    snap = snapshot_sources()
    ok, elapsed = build_debug_app()
    if not ok:
        log(f"❌ 首次编译失败（耗时 {elapsed:.2f}s），请修复以上错误；脚本将继续监听改动...")
        current_proc: subprocess.Popen[bytes] | None = None
    else:
        sync_dev_bundle(bin_dir, sync_resources=True)
        if args.once:
            cleanup_orphan_dev_processes()
            proc = start_dev_app(args, detach=True)
            time.sleep(0.5)
            if proc.poll() is None:
                log(f"✅ 编译完成（{elapsed:.2f}s），已启动 Antigravity View Dev (PID {proc.pid})")
                return 0
            log(f"❌ 启动失败，进程已提前退出（exit={proc.returncode}）")
            return 1
        current_proc = start_dev_app(args)
        log(f"✅ 编译完成（{elapsed:.2f}s），已启动 Antigravity View Dev (PID {current_proc.pid})")

    if args.once:
        return 1

    log("👀 开始监听 Sources/ 与 Package.swift 改动（按 Ctrl+C 退出）...")
    pending_rebuild = False

    try:
        while not stop_requested:
            time.sleep(0.25)
            new_snap = snapshot_sources()
            changed = diff_snapshots(snap, new_snap)
            if not changed and not pending_rebuild:
                continue

            if changed:
                # 350ms 防抖，合并多文件连续写入
                debounce_until = time.monotonic() + 0.35
                while time.monotonic() < debounce_until and not stop_requested:
                    time.sleep(0.1)
                    latest = snapshot_sources()
                    more = diff_snapshots(new_snap, latest)
                    if more:
                        new_snap = latest
                        debounce_until = time.monotonic() + 0.35
                if stop_requested:
                    break
                changed = diff_snapshots(snap, new_snap)
                snap = new_snap
                preview = ", ".join(changed[:4]) + (f" 等 {len(changed)} 处" if len(changed) > 4 else "")
                log(f"🔄 检测到变更: {preview}")
            else:
                changed = []

            pending_rebuild = False
            sync_res = any(
                c.startswith("Sources/AntigravityServices/Resources/") or c == "Package.swift"
                for c in changed
            )

            ok, elapsed = build_debug_app()
            if not ok:
                log(f"❌ 编译失败（耗时 {elapsed:.2f}s），保留当前运行实例，继续监听...")
                continue

            after_snap = snapshot_sources()
            if diff_snapshots(snap, after_snap):
                pending_rebuild = True
                log(f"⏳ 编译完成（{elapsed:.2f}s），期间又有新改动，准备再次增量编译...")
                continue

            sync_dev_bundle(bin_dir, sync_resources=sync_res)
            stop_proc(current_proc)
            current_proc = start_dev_app(args)
            log(f"🚀 重载完成（编译 {elapsed:.2f}s），新实例 PID {current_proc.pid}")
    finally:
        log("🛑 正在停止 Antigravity View Dev...")
        stop_proc(current_proc)

    return 0


if __name__ == "__main__":
    sys.exit(main())
PY
