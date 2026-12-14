import AntigravityCore
import AppKit
import SwiftUI

@MainActor
final class AntigravityAppDelegate: NSObject, NSApplicationDelegate {
    var appState: AppState?
    var menuBarController: MenuBarController?

    private var sigtermSource: DispatchSourceSignal?
    private var windowObservers: [NSObjectProtocol] = []
    private var didRestoreDevFrame = false

    private var isDevReload: Bool {
        ProcessInfo.processInfo.environment["ANTIGRAVITY_VIEW_DEV_RELOAD"] == "1"
    }

    private var isDevNoActivate: Bool {
        ProcessInfo.processInfo.environment["ANTIGRAVITY_VIEW_DEV_NO_ACTIVATE"] == "1"
    }

    func applicationDidFinishLaunching(_ notification: Notification) {
        NSApp.setActivationPolicy(.regular)
        NSWindow.allowsAutomaticWindowTabbing = false
        for win in NSApp.windows {
            win.tabbingMode = .disallowed
        }
        let tabbingObserver = NotificationCenter.default.addObserver(
            forName: NSWindow.didBecomeMainNotification,
            object: nil,
            queue: .main
        ) { note in
            let objAddr = note.object.map { ObjectIdentifier($0 as AnyObject) }
            MainActor.assumeIsolated {
                if let win = NSApp.windows.first(where: { ObjectIdentifier($0) == objAddr }) {
                    win.tabbingMode = .disallowed
                }
            }
        }
        windowObservers.append(tabbingObserver)

        if let iconUrl = Bundle.main.url(forResource: "AppIcon", withExtension: "icns"),
           let iconImg = NSImage(contentsOf: iconUrl) {
            NSApp.applicationIconImage = iconImg
        }
        guard isDevReload else { return }
        installDevReloadLifecycleHooks()
    }

    func application(_ application: NSApplication, open urls: [URL]) {
        for url in urls {
            appState?.handleIncomingDeepLink(url.absoluteString)
        }
        NSApp.activate(ignoringOtherApps: true)
    }

    func applicationWillTerminate(_ notification: Notification) {
        if isDevReload {
            saveMainWindowFrame()
        }
        for obs in windowObservers {
            NotificationCenter.default.removeObserver(obs)
        }
        windowObservers.removeAll()
        sigtermSource?.cancel()
        sigtermSource = nil

        guard let state = appState else { return }
        let sem = DispatchSemaphore(value: 0)
        Task.detached {
            await state.shutdownGracefully()
            sem.signal()
        }
        _ = sem.wait(timeout: .now() + (isDevReload ? 0.6 : 0.9))
    }

    private func installDevReloadLifecycleHooks() {
        signal(SIGTERM, SIG_IGN)
        let source = DispatchSource.makeSignalSource(signal: SIGTERM, queue: .main)
        source.setEventHandler {
            MainActor.assumeIsolated {
                NSApp.terminate(nil)
            }
        }
        source.resume()
        sigtermSource = source

        let nc = NotificationCenter.default
        let handleWindow: @Sendable (Notification) -> Void = { [weak self] note in
            let name = note.name
            let objAddr = note.object.map { ObjectIdentifier($0 as AnyObject) }
            MainActor.assumeIsolated {
                guard let self,
                      let win = NSApp.windows.first(where: { ObjectIdentifier($0) == objAddr }),
                      self.isMainAppWindow(win) else { return }
                self.restoreDevWindowFrameIfNeeded(win)
                if name == NSWindow.didMoveNotification || name == NSWindow.didResizeNotification {
                    UserDefaults.standard.set(NSStringFromRect(win.frame), forKey: "dev.lastMainWindowFrame")
                }
            }
        }
        windowObservers.append(contentsOf: [
            nc.addObserver(forName: NSWindow.didBecomeMainNotification, object: nil, queue: .main, using: handleWindow),
            nc.addObserver(forName: NSWindow.didMoveNotification, object: nil, queue: .main, using: handleWindow),
            nc.addObserver(forName: NSWindow.didResizeNotification, object: nil, queue: .main, using: handleWindow)
        ])

        // 兜底：部分情况下冷启动主窗口已创建但未触发 didBecomeMain（例如 no-activate 模式）
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.15) { [weak self] in
            guard let self else { return }
            if let win = NSApp.windows.first(where: { self.isMainAppWindow($0) }) {
                self.restoreDevWindowFrameIfNeeded(win)
                if self.isDevNoActivate {
                    win.orderFrontRegardless()
                } else {
                    NSApp.activate(ignoringOtherApps: true)
                    win.makeKeyAndOrderFront(nil)
                }
            }
        }
    }

    private func isMainAppWindow(_ window: NSWindow) -> Bool {
        window.canBecomeMain && window.level == .normal
    }

    private func restoreDevWindowFrameIfNeeded(_ window: NSWindow) {
        guard !didRestoreDevFrame else { return }
        didRestoreDevFrame = true
        if let raw = UserDefaults.standard.string(forKey: "dev.lastMainWindowFrame") {
            let rect = NSRectFromString(raw)
            if rect.width >= 400 && rect.height >= 400 {
                window.setFrame(rect, display: true)
            }
        }
        if isDevNoActivate {
            window.orderFrontRegardless()
        } else {
            NSApp.activate(ignoringOtherApps: true)
        }
    }

    private func saveMainWindowFrame() {
        if let win = NSApp.windows.first(where: { isMainAppWindow($0) }) {
            UserDefaults.standard.set(NSStringFromRect(win.frame), forKey: "dev.lastMainWindowFrame")
        }
    }
}

@main
struct AntigravityViewApp: App {
    @NSApplicationDelegateAdaptor(AntigravityAppDelegate.self) private var delegate
    @Environment(\.openWindow) private var openWindow
    @State private var appState: AppState

    init() {
        let state = try! AppState()
        _appState = State(initialValue: state)
    }

    var body: some Scene {
        Window("Antigravity View", id: "main") {
            SidebarShellView(appState: appState)
            .frame(minWidth: 880, minHeight: 580)
            .preferredColorScheme(preferredColorScheme)
            .task {
                if delegate.appState == nil {
                    delegate.appState = appState
                    let mbc = MenuBarController(
                        appState: appState,
                        onOpenMainWindow: {
                            openWindow(id: "main")
                            NSApp.activate(ignoringOtherApps: true)
                            NSApp.windows.first(where: { $0.canBecomeMain })?.makeKeyAndOrderFront(nil)
                        }
                    )
                    delegate.menuBarController = mbc
                    appState.onMenuBarNeedsRefresh = { mbc.refresh() }
                    await appState.bootstrap()
                }
            }
        }
        .windowStyle(.hiddenTitleBar)
        .defaultSize(width: 1180, height: 780)
        .commands {
            CommandGroup(replacing: .newItem) {}
        }
    }

    private var preferredColorScheme: ColorScheme? {
        switch appState.config.themeMode {
        case .system: return nil
        case .light: return .light
        case .dark: return .dark
        }
    }
}
