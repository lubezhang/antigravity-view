//! macOS process inspector & controller using `ps`, `proc_pidpath`, and `sysctl(KERN_PROCARGS2)`
//! (zero TCC prompts, space-safe argv, concurrent pipe draining, 3-phase shutdown).
//!
//! Matches `Sources/AntigravityServices/Client/MacOSProcessController.swift`.

use std::collections::{BTreeMap, HashSet};
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use antigravity_core::models::InstanceRegistryKind;
use serde::{Deserialize, Serialize};

use crate::client::detector::ClientDetector;
use crate::error::{ServiceError, ServiceResult};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RunningClientProcess {
    pub pid: i32,
    pub executable_path: String,
    pub argv: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user_data_dir: Option<String>,
    pub preserved_debug_args: Vec<String>,
}

/// macOS process inspector & controller using `ps`, `proc_pidpath`, and `sysctl(KERN_PROCARGS2)`.
pub struct MacOSProcessController;

impl MacOSProcessController {
    pub const HELPER_MARKERS: &'static [&'static str] = &[
        "--type=",
        "helper",
        "plugin",
        "renderer",
        "gpu",
        "crashpad",
        "utility",
        "audio",
        "sandbox",
        "--node-ipc",
        "--clientprocessid=",
        "/resources/app/extensions/",
        "\\resources\\app\\extensions\\",
    ];

    pub fn default_user_data_dir(kind: InstanceRegistryKind) -> String {
        let home = dirs::home_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .to_string_lossy()
            .into_owned();
        let app_support = format!("{home}/Library/Application Support");
        match kind {
            InstanceRegistryKind::Desktop => format!("{app_support}/Antigravity"),
            InstanceRegistryKind::Ide => format!("{app_support}/Antigravity IDE"),
        }
    }

    /// List main Desktop or IDE processes for the current user, excluding Antigravity View/Tools
    /// and all 13 helper/renderer/crashpad/extension markers.
    pub fn list_main_processes(kind: InstanceRegistryKind) -> Vec<RunningClientProcess> {
        let euid = current_euid();
        let Some(output) = Self::run_capture("/bin/ps", &["-axww", "-o", "uid=,pid=,command="], None)
        else {
            return Vec::new();
        };

        let ide_marker = "antigravity ide.app/contents/";
        let desktop_marker = "antigravity.app/contents/macos/";
        let mut results = Vec::new();

        for line in output.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            let Some((uid_str, rest)) = split_first_ws(trimmed) else {
                continue;
            };
            let Some((pid_str, cmd_line)) = split_first_ws(rest) else {
                continue;
            };
            let (Ok(uid), Ok(pid)) = (uid_str.parse::<u32>(), pid_str.parse::<i32>()) else {
                continue;
            };
            if uid != euid {
                continue;
            }

            let lower = cmd_line.to_lowercase();

            // Exclude unrelated tools / crashpad / helpers
            if lower.contains("antigravity tools.app/contents/")
                || lower.contains("antigravity view.app/contents/")
            {
                continue;
            }
            if Self::HELPER_MARKERS.iter().any(|m| lower.contains(m)) {
                continue;
            }

            match kind {
                InstanceRegistryKind::Ide => {
                    if !lower.contains(ide_marker) {
                        continue;
                    }
                }
                InstanceRegistryKind::Desktop => {
                    if !lower.contains(desktop_marker) || lower.contains(ide_marker) {
                        continue;
                    }
                }
            }

            let exe_path = Self::executable_path(pid).unwrap_or_default();
            let argv = Self::read_exact_argv(pid)
                .unwrap_or_else(|| cmd_line.split_whitespace().map(str::to_string).collect());
            let user_data_dir = Self::extract_user_data_dir(&argv);
            let debug_args = Self::extract_preserved_debug_args(&argv);

            results.push(RunningClientProcess {
                pid,
                executable_path: exe_path,
                argv,
                user_data_dir,
                preserved_debug_args: debug_args,
            });
        }
        results
    }

    /// Alias matching Swift `listRunningProcesses(for:)`.
    pub fn list_running_processes(kind: InstanceRegistryKind) -> Vec<RunningClientProcess> {
        Self::list_main_processes(kind)
    }

    pub fn matching_processes(
        kind: InstanceRegistryKind,
        user_data_dir: Option<&str>,
        is_default: bool,
    ) -> Vec<RunningClientProcess> {
        let all = Self::list_main_processes(kind);
        let default_dir = normalize_path_string(&Self::default_user_data_dir(kind));
        let target_dir = user_data_dir.map(normalize_path_string);

        all.into_iter()
            .filter(|proc| {
                let proc_dir = proc.user_data_dir.as_deref().map(normalize_path_string);
                if is_default {
                    return proc_dir.is_none() || proc_dir.as_deref() == Some(default_dir.as_str());
                }
                let Some(ref target) = target_dir else {
                    return false;
                };
                proc_dir.as_deref() == Some(target.as_str())
            })
            .collect()
    }

    /// 列出指定 `.app` 包下当前用户全部存活进程（含主进程、language_server、Helper、Sidecar 等），排除自身进程。
    pub fn list_all_bundle_processes(app_bundle_path: &str) -> Vec<i32> {
        let trimmed = app_bundle_path.trim();
        if trimmed.is_empty() {
            return Vec::new();
        }

        let self_pid = std::process::id() as i32;
        let euid = current_euid();
        let Some(output) = Self::run_capture("/bin/ps", &["-ax", "-o", "uid=,pid=,comm="], None)
        else {
            return Vec::new();
        };

        let mut prefixes = HashSet::new();
        let normalized = normalize_path_string(trimmed);
        let norm_trimmed = normalized.trim_matches('/');
        if !norm_trimmed.is_empty() {
            prefixes.insert(format!("/{norm_trimmed}/contents/").to_lowercase());
        }
        if let Ok(resolved_pb) = std::fs::canonicalize(trimmed) {
            let resolved = resolved_pb.to_string_lossy();
            let res_trimmed = resolved.trim_matches('/');
            if !res_trimmed.is_empty() {
                prefixes.insert(format!("/{res_trimmed}/contents/").to_lowercase());
            }
        }
        if prefixes.is_empty() {
            return Vec::new();
        }

        let mut pids = Vec::new();
        for line in output.lines() {
            let clean = line.trim();
            if clean.is_empty() {
                continue;
            }
            let Some((uid_str, rest)) = split_first_ws(clean) else {
                continue;
            };
            let Some((pid_str, comm)) = split_first_ws(rest) else {
                continue;
            };
            let (Ok(uid), Ok(pid)) = (uid_str.parse::<u32>(), pid_str.parse::<i32>()) else {
                continue;
            };
            if uid != euid || pid == self_pid || pid <= 0 {
                continue;
            }

            let cmd_lower = comm.to_lowercase();
            let exe_lower = Self::executable_path(pid)
                .unwrap_or_default()
                .to_lowercase();
            let matched = prefixes.iter().any(|prefix| {
                if !exe_lower.is_empty() {
                    exe_lower.starts_with(prefix)
                } else {
                    cmd_lower.starts_with(prefix)
                }
            });
            if matched {
                pids.push(pid);
            }
        }
        pids
    }

    /// 彻底关闭指定 `.app` 的全部进程树（主进程 + `language_server` + Helper/Sidecar）：
    /// 1) Phase 1: Graceful `SIGTERM` to main processes, wait up to 4.0s
    /// 2) Phase 2: `SIGTERM` to all remaining bundle processes (including orphaned `language_server`), wait up to 2.5s
    /// 3) Phase 3: `SIGKILL` to stubborn leftovers, wait up to 6.0s
    ///
    /// Plus 250ms settle sleep once 0 writers remain.
    pub fn stop_app_bundle_completely(app_bundle_path: &str, main_pids: &[i32]) -> bool {
        let initial_all = Self::list_all_bundle_processes(app_bundle_path);
        if main_pids.is_empty() && initial_all.is_empty() {
            return true;
        }

        // Phase 1: Graceful quit main processes so Electron & language_server shut down cleanly
        let graceful_targets: &[i32] = if main_pids.is_empty() {
            &initial_all
        } else {
            main_pids
        };
        for &pid in graceful_targets {
            send_sigterm(pid);
        }
        if wait_for_bundle_processes_exit(app_bundle_path, Duration::from_secs(4)) {
            std::thread::sleep(Duration::from_millis(250));
            return true;
        }

        // Phase 2: SIGTERM any remaining processes inside the bundle (including orphaned language_server)
        let after_graceful = Self::list_all_bundle_processes(app_bundle_path);
        for pid in after_graceful {
            if Self::is_process_alive(pid) {
                send_sigterm(pid);
            }
        }
        if wait_for_bundle_processes_exit(app_bundle_path, Duration::from_millis(2500)) {
            std::thread::sleep(Duration::from_millis(250));
            return true;
        }

        // Phase 3: SIGKILL stubborn leftovers and verify 0 writers remain
        let stubborn = Self::list_all_bundle_processes(app_bundle_path);
        for pid in stubborn {
            if Self::is_process_alive(pid) {
                send_sigkill(pid);
            }
        }
        let clean = wait_for_bundle_processes_exit(app_bundle_path, Duration::from_secs(6));
        if clean {
            std::thread::sleep(Duration::from_millis(250));
        }
        clean
    }

    /// Graceful stop (`SIGTERM`, wait 2s), or force kill (`SIGKILL`, wait 20s + 6s retry).
    pub fn stop_processes(pids: &[i32], force_for_restart: bool) -> bool {
        if pids.is_empty() {
            return true;
        }
        if !force_for_restart {
            for &pid in pids {
                send_sigterm(pid);
            }
            if Self::wait_for_exit(pids, Duration::from_secs(2)) {
                return true;
            }
        }

        for &pid in pids {
            if Self::is_process_alive(pid) {
                send_sigkill(pid);
            }
        }
        if Self::wait_for_exit(pids, Duration::from_secs(20)) {
            return true;
        }

        // Secondary retry for lingering processes
        for &pid in pids {
            if Self::is_process_alive(pid) {
                send_sigkill(pid);
            }
        }
        Self::wait_for_exit(pids, Duration::from_secs(6))
    }

    /// Bring a running `.app` process window to the foreground without TCC Automation prompts.
    pub fn focus_process(pid: i32) -> bool {
        let Some(exe) = Self::executable_path(pid) else {
            return false;
        };
        let mut cur = PathBuf::from(&exe);
        while !cur
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|ext| ext.eq_ignore_ascii_case("app"))
        {
            let Some(parent) = cur.parent() else {
                return false;
            };
            if parent == cur {
                return false;
            }
            cur = parent.to_path_buf();
        }
        Command::new("/usr/bin/open")
            .args(["-a"])
            .arg(&cur)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
    }

    /// Launch Desktop or IDE on macOS with sanitized environment, proxy env pairs, and Electron args.
    #[allow(clippy::too_many_arguments)]
    pub fn launch_app(
        app_bundle_path: &str,
        is_ide: bool,
        user_data_dir: Option<&str>,
        is_default_instance: bool,
        extra_args: &[String],
        proxy_env: &BTreeMap<String, String>,
        proxy_electron_args: &[String],
        cdp_args: &[String],
    ) -> ServiceResult<Option<i32>> {
        let app_path = PathBuf::from(app_bundle_path);
        let mut electron_args: Vec<String> = Vec::new();
        if !is_default_instance {
            if let Some(dir) = user_data_dir.filter(|d| !d.is_empty()) {
                electron_args.push(format!("--user-data-dir={dir}"));
            }
        }
        electron_args.extend(Self::strip_managed_proxy_flags(extra_args));
        electron_args.extend(proxy_electron_args.iter().cloned());
        electron_args.extend(cdp_args.iter().cloned());

        let base_env: BTreeMap<String, String> = std::env::vars().collect();

        if is_default_instance {
            let kind = if is_ide {
                InstanceRegistryKind::Ide
            } else {
                InstanceRegistryKind::Desktop
            };
            // 先干净执行 `open -a`，若 4s 内未拉起新主进程则回退 `open -n -a`
            let attempts: [(bool, Duration); 2] = [
                (false, Duration::from_secs(4)),
                (true, Duration::from_secs(6)),
            ];
            let clean_env = Self::sanitize_macos_gui_launch_env(&base_env, false);

            for (force_new, wait_dur) in attempts {
                let mut open_args: Vec<String> = Vec::new();
                for (k, v) in proxy_env {
                    open_args.push("--env".to_string());
                    open_args.push(format!("{k}={v}"));
                }
                if force_new {
                    open_args.push("-n".to_string());
                }
                open_args.push("-a".to_string());
                open_args.push(app_path.to_string_lossy().into_owned());
                if !electron_args.is_empty() {
                    open_args.push("--args".to_string());
                    open_args.extend(electron_args.iter().cloned());
                }

                let mut cmd = Command::new("/usr/bin/open");
                cmd.args(&open_args)
                    .env_clear()
                    .envs(&clean_env)
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null());
                let mut child = cmd.spawn()?;
                let _ = child.wait();

                let deadline = Instant::now() + wait_dur;
                while Instant::now() < deadline {
                    if let Some(hit) = Self::matching_processes(kind, user_data_dir, true).first() {
                        let _ = Self::focus_process(hit.pid);
                        return Ok(Some(hit.pid));
                    }
                    std::thread::sleep(Duration::from_millis(200));
                }
            }
            Ok(None)
        } else {
            let exe_path = ClientDetector::resolve_executable_inside_bundle(&app_path, is_ide)
                .ok_or_else(|| {
                    ServiceError::Message(format!("未找到可执行文件: {app_bundle_path}"))
                })?;

            let mut env = Self::sanitize_macos_gui_launch_env(&base_env, true);
            for (k, v) in proxy_env {
                env.insert(k.clone(), v.clone());
            }

            let child = Command::new(&exe_path)
                .args(&electron_args)
                .env_clear()
                .envs(&env)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()?;
            Ok(Some(child.id() as i32))
        }
    }

    pub fn sanitize_macos_gui_launch_env(
        base: &BTreeMap<String, String>,
        strip_jetski_token: bool,
    ) -> BTreeMap<String, String> {
        let mut env = base.clone();
        env.remove("__CFBundleIdentifier");
        env.remove("XPC_SERVICE_NAME");
        env.remove("NODE_OPTIONS");
        if strip_jetski_token {
            env.remove("JETSKI_OAUTH_TOKEN");
        }
        env
    }

    pub fn strip_managed_proxy_flags(args: &[String]) -> Vec<String> {
        const MANAGED_PREFIXES: &[&str] = &[
            "--proxy-server",
            "--proxy-pac-url",
            "--proxy-bypass-list",
            "--no-proxy-server",
            "--proxy-auto-detect",
        ];
        let mut result = Vec::with_capacity(args.len());
        let mut skip_next = false;
        for arg in args {
            if skip_next {
                skip_next = false;
                continue;
            }
            let lower = arg.to_lowercase();
            if MANAGED_PREFIXES.contains(&lower.as_str()) {
                if lower != "--no-proxy-server" && lower != "--proxy-auto-detect" {
                    skip_next = true;
                }
                continue;
            }
            if MANAGED_PREFIXES
                .iter()
                .any(|p| lower.starts_with(p) && lower.as_bytes().get(p.len()) == Some(&b'='))
            {
                continue;
            }
            result.push(arg.clone());
        }
        result
    }

    /// Extract `--user-data-dir` (taking the last occurrence before `--`).
    pub fn extract_user_data_dir(argv: &[String]) -> Option<String> {
        let mut found: Option<String> = None;
        let mut i = 1;
        while i < argv.len() {
            let arg = &argv[i];
            if arg == "--" {
                break;
            }
            if arg == "--user-data-dir"
                && i + 1 < argv.len()
                && !argv[i + 1].starts_with("--")
            {
                let v = argv[i + 1].trim();
                if !v.is_empty() {
                    found = Some(v.to_string());
                }
                i += 2;
                continue;
            }
            if let Some(rest) = arg.strip_prefix("--user-data-dir=") {
                let v = rest.trim();
                if !v.is_empty() {
                    found = Some(v.to_string());
                }
            }
            i += 1;
        }
        found
    }

    /// Preserve user's legitimate loopback `--remote-debugging-*` args while stripping cockpit's auto-injected pair.
    pub fn extract_preserved_debug_args(argv: &[String]) -> Vec<String> {
        let mut out = Vec::new();
        let mut i = 1;
        while i < argv.len() {
            let arg = &argv[i];
            if arg == "--" {
                break;
            }
            // Recognize our own temporary adjacent pair and skip it
            if arg == "--remote-debugging-address=127.0.0.1"
                && i + 1 < argv.len()
                && argv[i + 1].starts_with("--remote-debugging-port=")
            {
                i += 2;
                continue;
            }
            if arg.starts_with("--remote-debugging-port=")
                || arg.starts_with("--remote-debugging-address=")
                || arg == "--remote-debugging-pipe"
            {
                out.push(arg.clone());
            } else if (arg == "--remote-debugging-port" || arg == "--remote-debugging-address")
                && i + 1 < argv.len()
            {
                out.push(arg.clone());
                out.push(argv[i + 1].clone());
                i += 2;
                continue;
            }
            i += 1;
        }
        out
    }

    /// Exact space-safe `argv` via macOS `sysctl` `KERN_PROCARGS2`.
    #[cfg(target_os = "macos")]
    pub fn read_exact_argv(pid: i32) -> Option<Vec<String>> {
        if pid <= 0 {
            return None;
        }
        let mut mib: [libc::c_int; 3] = [libc::CTL_KERN, libc::KERN_PROCARGS2, pid];
        let mut size: libc::size_t = 0;
        let rc = unsafe {
            libc::sysctl(
                mib.as_mut_ptr(),
                3,
                std::ptr::null_mut(),
                &mut size,
                std::ptr::null_mut(),
                0,
            )
        };
        if rc != 0 || size <= std::mem::size_of::<i32>() {
            return None;
        }

        let mut buf = vec![0u8; size.saturating_add(256)];
        let mut actual_size = buf.len();
        let rc2 = unsafe {
            libc::sysctl(
                mib.as_mut_ptr(),
                3,
                buf.as_mut_ptr().cast(),
                &mut actual_size,
                std::ptr::null_mut(),
                0,
            )
        };
        if rc2 != 0 || actual_size <= std::mem::size_of::<i32>() {
            return None;
        }

        let argc = i32::from_ne_bytes([buf[0], buf[1], buf[2], buf[3]]);
        if argc <= 0 {
            return None;
        }

        let mut idx = std::mem::size_of::<i32>();
        // Skip exec_path string
        while idx < actual_size && buf[idx] != 0 {
            idx += 1;
        }
        // Skip trailing NUL padding
        while idx < actual_size && buf[idx] == 0 {
            idx += 1;
        }

        let mut args = Vec::with_capacity(argc as usize);
        while idx < actual_size && args.len() < argc as usize {
            let start = idx;
            while idx < actual_size && buf[idx] != 0 {
                idx += 1;
            }
            args.push(String::from_utf8_lossy(&buf[start..idx]).into_owned());
            idx += 1;
        }
        if args.is_empty() {
            None
        } else {
            Some(args)
        }
    }

    #[cfg(not(target_os = "macos"))]
    pub fn read_exact_argv(_pid: i32) -> Option<Vec<String>> {
        None
    }

    #[cfg(target_os = "macos")]
    pub fn executable_path(pid: i32) -> Option<String> {
        extern "C" {
            fn proc_pidpath(
                pid: libc::c_int,
                buffer: *mut libc::c_void,
                buffersize: u32,
            ) -> libc::c_int;
        }

        if pid <= 0 {
            return None;
        }
        let mut buf = vec![0u8; 4096];
        let len = unsafe { proc_pidpath(pid, buf.as_mut_ptr().cast(), buf.len() as u32) };
        if len <= 0 {
            return None;
        }
        let len = (len as usize).min(buf.len());
        Some(String::from_utf8_lossy(&buf[..len]).into_owned())
    }

    #[cfg(not(target_os = "macos"))]
    pub fn executable_path(_pid: i32) -> Option<String> {
        None
    }

    pub fn is_process_alive(pid: i32) -> bool {
        if pid <= 0 {
            return false;
        }
        #[cfg(unix)]
        {
            if unsafe { libc::kill(pid, 0) } == 0 {
                return true;
            }
            std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
        }
        #[cfg(not(unix))]
        {
            false
        }
    }

    pub fn wait_for_exit(pids: &[i32], timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        while Instant::now() < deadline {
            if pids.iter().all(|&p| !Self::is_process_alive(p)) {
                return true;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        pids.iter().all(|&p| !Self::is_process_alive(p))
    }

    /// Run an external executable and capture stdout with concurrent pipe draining
    /// so >220KB stdout never fills the POSIX pipe buffer and deadlocks.
    pub fn run_capture(
        executable: &str,
        arguments: &[&str],
        timeout: Option<Duration>,
    ) -> Option<String> {
        let timeout = timeout.unwrap_or_else(|| Duration::from_secs(5));
        let mut child = Command::new(executable)
            .args(arguments)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .ok()?;

        let mut stdout_pipe = child.stdout.take()?;
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            let _ = stdout_pipe.read_to_end(&mut buf);
            let _ = tx.send(buf);
        });

        let pid = child.id() as i32;
        let deadline = Instant::now() + timeout;
        loop {
            match child.try_wait() {
                Ok(Some(_)) => break,
                Ok(None) => {
                    if Instant::now() >= deadline {
                        send_sigterm(pid);
                        let kill_deadline = Instant::now() + Duration::from_millis(400);
                        while Instant::now() < kill_deadline {
                            if child.try_wait().ok().flatten().is_some() {
                                break;
                            }
                            std::thread::sleep(Duration::from_millis(20));
                        }
                        if child.try_wait().ok().flatten().is_none() {
                            let _ = child.kill();
                            let _ = child.wait();
                        }
                        let _ = rx.recv_timeout(Duration::from_millis(500));
                        return None;
                    }
                    std::thread::sleep(Duration::from_millis(20));
                }
                Err(_) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return None;
                }
            }
        }

        let data = rx.recv_timeout(Duration::from_secs(2)).unwrap_or_default();
        Some(String::from_utf8_lossy(&data).into_owned())
    }
}

fn wait_for_bundle_processes_exit(app_bundle_path: &str, timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if MacOSProcessController::list_all_bundle_processes(app_bundle_path).is_empty() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(120));
    }
    MacOSProcessController::list_all_bundle_processes(app_bundle_path).is_empty()
}

fn current_euid() -> u32 {
    #[cfg(unix)]
    {
        unsafe { libc::geteuid() }
    }
    #[cfg(not(unix))]
    {
        0
    }
}

fn send_sigterm(pid: i32) {
    if pid <= 0 {
        return;
    }
    #[cfg(unix)]
    unsafe {
        let _ = libc::kill(pid, libc::SIGTERM);
    }
    #[cfg(windows)]
    {
        let _ = Command::new("taskkill")
            .args(["/PID", &pid.to_string()])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
}

fn send_sigkill(pid: i32) {
    if pid <= 0 {
        return;
    }
    #[cfg(unix)]
    unsafe {
        let _ = libc::kill(pid, libc::SIGKILL);
    }
    #[cfg(windows)]
    {
        let _ = Command::new("taskkill")
            .args(["/F", "/T", "/PID", &pid.to_string()])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
}

fn split_first_ws(input: &str) -> Option<(&str, &str)> {
    let trimmed = input.trim_start();
    let idx = trimmed.find(char::is_whitespace)?;
    let first = &trimmed[..idx];
    let rest = trimmed[idx..].trim_start();
    if first.is_empty() || rest.is_empty() {
        None
    } else {
        Some((first, rest))
    }
}

pub(crate) fn normalize_path_string(raw: &str) -> String {
    let mut out = PathBuf::new();
    for comp in Path::new(raw).components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                if !out.pop() {
                    out.push(comp);
                }
            }
            _ => out.push(comp),
        }
    }
    if out.as_os_str().is_empty() {
        ".".to_string()
    } else {
        out.to_string_lossy().into_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_send_sync<T: Send + Sync>() {}

    #[test]
    fn test_process_arg_parsing() {
        assert_send_sync::<RunningClientProcess>();

        let argv: Vec<String> = vec![
            "/Applications/Antigravity.app/Contents/MacOS/Antigravity",
            "--user-data-dir",
            "/tmp/my profile",
            "--remote-debugging-address=127.0.0.1",
            "--remote-debugging-port=54321",
            "--remote-debugging-port=9222",
        ]
        .into_iter()
        .map(str::to_string)
        .collect();

        assert_eq!(
            MacOSProcessController::extract_user_data_dir(&argv).as_deref(),
            Some("/tmp/my profile")
        );
        let preserved = MacOSProcessController::extract_preserved_debug_args(&argv);
        assert_eq!(preserved, vec!["--remote-debugging-port=9222".to_string()]);

        // Proxy flag stripping
        let dirty_args: Vec<String> = vec![
            "--foo",
            "--proxy-server=http://1.2.3.4:8080",
            "--proxy-bypass-list",
            "localhost",
            "--no-proxy-server",
            "--bar=1",
        ]
        .into_iter()
        .map(str::to_string)
        .collect();
        assert_eq!(
            MacOSProcessController::strip_managed_proxy_flags(&dirty_args),
            vec!["--foo".to_string(), "--bar=1".to_string()]
        );

        // Env sanitization
        let mut base = BTreeMap::new();
        base.insert("__CFBundleIdentifier".into(), "com.test".into());
        base.insert("XPC_SERVICE_NAME".into(), "xpc".into());
        base.insert("NODE_OPTIONS".into(), "--max-old-space-size=4096".into());
        base.insert("JETSKI_OAUTH_TOKEN".into(), "secret".into());
        base.insert("PATH".into(), "/usr/bin".into());

        let clean_default = MacOSProcessController::sanitize_macos_gui_launch_env(&base, false);
        assert!(!clean_default.contains_key("__CFBundleIdentifier"));
        assert!(!clean_default.contains_key("XPC_SERVICE_NAME"));
        assert!(!clean_default.contains_key("NODE_OPTIONS"));
        assert!(clean_default.contains_key("JETSKI_OAUTH_TOKEN"));
        assert_eq!(clean_default.get("PATH").map(String::as_str), Some("/usr/bin"));

        let clean_custom = MacOSProcessController::sanitize_macos_gui_launch_env(&base, true);
        assert!(!clean_custom.contains_key("JETSKI_OAUTH_TOKEN"));
    }

    #[test]
    fn test_run_capture_large_stdout_no_deadlock() {
        let start = Instant::now();
        #[cfg(unix)]
        let out = MacOSProcessController::run_capture(
            "/usr/bin/python3",
            &["-c", "print('A' * 220000)"],
            Some(Duration::from_secs(5)),
        );
        #[cfg(windows)]
        let out = {
            let candidates: &[(&str, &[&str])] = &[
                ("python", &["-c", "print('A' * 220000)"]),
                ("python3", &["-c", "print('A' * 220000)"]),
                ("py", &["-3", "-c", "print('A' * 220000)"]),
                (
                    "pwsh",
                    &["-NoProfile", "-Command", "[string]::new('A', 220000)"],
                ),
            ];
            candidates.iter().find_map(|(exe, args)| {
                MacOSProcessController::run_capture(exe, args, Some(Duration::from_secs(10)))
            })
        };
        let elapsed = start.elapsed();
        assert!(out.is_some());
        assert!(out.unwrap().len() >= 220_000);
        #[cfg(unix)]
        assert!(elapsed < Duration::from_secs(4));
        #[cfg(windows)]
        assert!(elapsed < Duration::from_secs(10));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn read_exact_argv_and_executable_path_on_self() {
        let pid = std::process::id() as i32;
        assert!(MacOSProcessController::is_process_alive(pid));
        let exe = MacOSProcessController::executable_path(pid);
        assert!(exe.as_deref().is_some_and(|s| !s.is_empty()));
        let argv = MacOSProcessController::read_exact_argv(pid);
        assert!(argv.as_ref().is_some_and(|a| !a.is_empty()));
    }
}
