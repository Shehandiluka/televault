import Flutter
import Photos
import PhotosUI
import Security
import UIKit
import UniformTypeIdentifiers

/// Native side of TeleVault on iOS.
///
/// * `core`           – forwards a JSON request to the Rust engine (tv_call). Long
///                      operations run on a serial queue, status reads on a
///                      concurrent queue so the UI can poll while a backup runs.
/// * PhotoKit         – lists the library and exports ORIGINAL resources with
///                      PHAssetResourceManager (HEIC stays HEIC, no transcoding,
///                      iCloud originals downloaded when needed).
/// * Destination      – folder chosen in the Files picker (external drive, SMB share,
///                      iCloud Drive, On My iPhone); remembered with a bookmark.
public class TeleVaultNativePlugin: NSObject, FlutterPlugin, UIDocumentPickerDelegate {
    private let engineQueue = DispatchQueue(label: "lk.swiftlabs.televault.engine", qos: .userInitiated)
    private let readQueue = DispatchQueue(label: "lk.swiftlabs.televault.read", qos: .userInitiated, attributes: .concurrent)
    private let exportQueue = DispatchQueue(label: "lk.swiftlabs.televault.export", qos: .userInitiated)
    private var pickResult: FlutterResult?
    private var accessedURL: URL?
    private var bgTask: UIBackgroundTaskIdentifier = .invalid
    private static let bookmarkKey = "televault.destination.bookmark"

    public static func register(with registrar: FlutterPluginRegistrar) {
        let channel = FlutterMethodChannel(name: "televault/native", binaryMessenger: registrar.messenger())
        let instance = TeleVaultNativePlugin()
        registrar.addMethodCallDelegate(instance, channel: channel)
    }

    public func handle(_ call: FlutterMethodCall, result: @escaping FlutterResult) {
        let args = call.arguments as? [String: Any] ?? [:]
        switch call.method {
        case "core":
            guard let json = args["json"] as? String else {
                result(FlutterError(code: "INVALID_INPUT", message: "missing json", details: nil))
                return
            }
            let queue = (args["long"] as? Bool ?? false) ? engineQueue : readQueue
            queue.async {
                let out = TeleVaultNativePlugin.coreCall(json)
                DispatchQueue.main.async { result(out) }
            }
        case "stop":
            tv_request_stop()
            result(true)
        case "paths":
            result(paths())
        case "photoAuthStatus":
            result(authString(PHPhotoLibrary.authorizationStatus(for: .readWrite)))
        case "requestPhotoAuth":
            PHPhotoLibrary.requestAuthorization(for: .readWrite) { status in
                DispatchQueue.main.async { result(self.authString(status)) }
            }
        case "presentLimitedPicker":
            if let vc = topViewController() {
                PHPhotoLibrary.shared().presentLimitedLibraryPicker(from: vc)
            }
            result(true)
        case "listAssets":
            readQueue.async {
                let list = self.listAssets()
                DispatchQueue.main.async { result(list) }
            }
        case "exportAsset":
            guard let id = args["id"] as? String, let dir = args["dir"] as? String else {
                result(FlutterError(code: "INVALID_INPUT", message: "id/dir", details: nil))
                return
            }
            exportAsset(id: id, dir: dir, result: result)
        case "pickFolder":
            pickFolder(result)
        case "resolveFolder":
            result(resolveFolder())
        case "saveToPhotos":
            guard let path = args["path"] as? String else {
                result(FlutterError(code: "INVALID_INPUT", message: "path", details: nil))
                return
            }
            saveToPhotos(path: path, isVideo: args["video"] as? Bool ?? false, result: result)
        case "keepAwake":
            UIApplication.shared.isIdleTimerDisabled = args["on"] as? Bool ?? false
            result(true)
        case "beginBackground":
            if bgTask == .invalid {
                bgTask = UIApplication.shared.beginBackgroundTask(withName: "TeleVaultBackup") { [weak self] in
                    // iOS is about to suspend us: park jobs cleanly at the next chunk.
                    tv_request_stop()
                    self?.endBackground()
                }
            }
            result(true)
        case "endBackground":
            endBackground()
            result(true)
        case "secretKey":
            // 32 random bytes kept in the Keychain (this device only). Used to
            // encrypt TDLib's local Telegram session database.
            guard let name = args["name"] as? String else {
                result(FlutterError(code: "INVALID_INPUT", message: "name", details: nil))
                return
            }
            result(TeleVaultNativePlugin.keychainSecret(name))
        case "deviceModel":
            result("\(UIDevice.current.model) iOS \(UIDevice.current.systemVersion)")
        case "freeSpace":
            let url = URL(fileURLWithPath: NSHomeDirectory())
            let v = try? url.resourceValues(forKeys: [.volumeAvailableCapacityForImportantUsageKey])
            result(v?.volumeAvailableCapacityForImportantUsage.map { NSNumber(value: $0) })
        default:
            result(FlutterMethodNotImplemented)
        }
    }

    // MARK: - Rust core

    static func coreCall(_ json: String) -> String {
        return json.withCString { ptr -> String in
            guard let out = tv_call(ptr) else {
                return "{\"ok\":false,\"code\":\"INTERNAL\",\"message\":\"no response\"}"
            }
            defer { tv_string_free(out) }
            return String(cString: out)
        }
    }

    // MARK: - Keychain

    static func keychainSecret(_ name: String) -> String? {
        let service = "lk.swiftlabs.televault"
        let query: [String: Any] = [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: service,
            kSecAttrAccount as String: name,
            kSecReturnData as String: true,
            kSecMatchLimit as String: kSecMatchLimitOne,
        ]
        var item: CFTypeRef?
        if SecItemCopyMatching(query as CFDictionary, &item) == errSecSuccess, let data = item as? Data {
            return data.base64EncodedString()
        }
        var bytes = [UInt8](repeating: 0, count: 32)
        guard SecRandomCopyBytes(kSecRandomDefault, bytes.count, &bytes) == errSecSuccess else { return nil }
        let data = Data(bytes)
        let add: [String: Any] = [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: service,
            kSecAttrAccount as String: name,
            kSecValueData as String: data,
            kSecAttrAccessible as String: kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly,
        ]
        guard SecItemAdd(add as CFDictionary, nil) == errSecSuccess else { return nil }
        return data.base64EncodedString()
    }

    // MARK: - Paths

    private func paths() -> [String: String] {
        let fm = FileManager.default
        let support = fm.urls(for: .applicationSupportDirectory, in: .userDomainMask)[0]
            .appendingPathComponent("TeleVault", isDirectory: true)
        let staging = support.appendingPathComponent("Staging", isDirectory: true)
        let docs = fm.urls(for: .documentDirectory, in: .userDomainMask)[0]
        let restore = docs.appendingPathComponent("Restored", isDirectory: true)
        for d in [support, staging, restore] {
            try? fm.createDirectory(at: d, withIntermediateDirectories: true)
        }
        var s = staging
        var rv = URLResourceValues()
        rv.isExcludedFromBackup = true
        try? s.setResourceValues(rv)
        return [
            "support": support.path,
            "db": support.appendingPathComponent("televault.db").path,
            "staging": staging.path,
            "restore": restore.path,
            "store": support.appendingPathComponent("app-state.json").path,
            "tdlib": support.appendingPathComponent("tdlib", isDirectory: true).path,
        ]
    }

    // MARK: - Photos

    private func authString(_ s: PHAuthorizationStatus) -> String {
        switch s {
        case .authorized: return "authorized"
        case .limited: return "limited"
        case .denied: return "denied"
        case .restricted: return "restricted"
        case .notDetermined: return "notDetermined"
        @unknown default: return "unknown"
        }
    }

    private func listAssets() -> [[String: Any]] {
        let opts = PHFetchOptions()
        opts.sortDescriptors = [NSSortDescriptor(key: "creationDate", ascending: false)]
        let fetch = PHAsset.fetchAssets(with: opts)
        var out: [[String: Any]] = []
        out.reserveCapacity(fetch.count)
        fetch.enumerateObjects { asset, _, _ in
            guard asset.mediaType == .image || asset.mediaType == .video else { return }
            out.append([
                "id": asset.localIdentifier,
                "type": asset.mediaType == .video ? "video" : "photo",
                "live": asset.mediaSubtypes.contains(.photoLive),
                "created": Int64((asset.creationDate?.timeIntervalSince1970 ?? 0) * 1000),
                "duration": asset.duration,
            ])
        }
        return out
    }

    private static func safeName(_ name: String) -> String {
        let bad = CharacterSet(charactersIn: "/\\:\0")
        let cleaned = name.components(separatedBy: bad).joined(separator: "_")
        return cleaned.isEmpty || cleaned == "." || cleaned == ".." ? "file" : cleaned
    }

    /// Export the ORIGINAL resources of an asset (photo / video / Live Photo's
    /// paired video / RAW alternate / audio). Edited renders are not exported:
    /// TeleVault preserves the originals byte for byte.
    private func exportAsset(id: String, dir: String, result: @escaping FlutterResult) {
        exportQueue.async {
            let fail: (String, String) -> Void = { code, msg in
                DispatchQueue.main.async { result(FlutterError(code: code, message: msg, details: nil)) }
            }
            guard let asset = PHAsset.fetchAssets(withLocalIdentifiers: [id], options: nil).firstObject else {
                fail("NOT_FOUND", "asset no longer exists")
                return
            }
            let wanted: [PHAssetResourceType] = [.photo, .video, .pairedVideo, .alternatePhoto, .audio]
            let resources = PHAssetResource.assetResources(for: asset).filter { wanted.contains($0.type) }
            let fm = FileManager.default
            let dirURL = URL(fileURLWithPath: dir, isDirectory: true)
            try? fm.removeItem(at: dirURL)
            do {
                try fm.createDirectory(at: dirURL, withIntermediateDirectories: true)
            } catch {
                fail("IO", error.localizedDescription)
                return
            }
            var written: [String] = []
            var used = Set<String>()
            for r in resources {
                var name = TeleVaultNativePlugin.safeName(r.originalFilename)
                if used.contains(name.lowercased()) { name = "\(r.type.rawValue)_\(name)" }
                used.insert(name.lowercased())
                let url = dirURL.appendingPathComponent(name)
                let opts = PHAssetResourceRequestOptions()
                opts.isNetworkAccessAllowed = true // download the original from iCloud if needed
                let sem = DispatchSemaphore(value: 0)
                var writeError: Error?
                PHAssetResourceManager.default().writeData(for: r, toFile: url, options: opts) { err in
                    writeError = err
                    sem.signal()
                }
                sem.wait()
                if let e = writeError {
                    fail("EXPORT_FAILED", e.localizedDescription)
                    return
                }
                if let d = asset.creationDate {
                    try? fm.setAttributes([.modificationDate: d], ofItemAtPath: url.path)
                }
                written.append(url.path)
            }
            DispatchQueue.main.async { result(["files": written]) }
        }
    }

    private func saveToPhotos(path: String, isVideo: Bool, result: @escaping FlutterResult) {
        let url = URL(fileURLWithPath: path)
        PHPhotoLibrary.shared().performChanges({
            let req = PHAssetCreationRequest.forAsset()
            let o = PHAssetResourceCreationOptions()
            o.originalFilename = url.lastPathComponent
            req.addResource(with: isVideo ? .video : .photo, fileURL: url, options: o)
        }) { ok, err in
            DispatchQueue.main.async {
                if ok {
                    result(true)
                } else {
                    result(FlutterError(code: "SAVE_FAILED", message: err?.localizedDescription ?? "failed", details: nil))
                }
            }
        }
    }

    // MARK: - Destination folder

    private func topViewController() -> UIViewController? {
        let scenes = UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }
        let windows = scenes.flatMap { $0.windows }
        var vc = (windows.first { $0.isKeyWindow } ?? windows.first)?.rootViewController
        while let presented = vc?.presentedViewController { vc = presented }
        return vc
    }

    private func pickFolder(_ result: @escaping FlutterResult) {
        guard let vc = topViewController() else {
            result(FlutterError(code: "NO_UI", message: "no view controller", details: nil))
            return
        }
        let picker = UIDocumentPickerViewController(forOpeningContentTypes: [UTType.folder])
        picker.delegate = self
        picker.allowsMultipleSelection = false
        pickResult = result
        vc.present(picker, animated: true)
    }

    public func documentPicker(_ controller: UIDocumentPickerViewController, didPickDocumentsAt urls: [URL]) {
        guard let r = pickResult else { return }
        pickResult = nil
        guard let url = urls.first else { r(nil); return }
        guard url.startAccessingSecurityScopedResource() else {
            r(FlutterError(code: "ACCESS_DENIED", message: "iOS did not grant access to that folder", details: nil))
            return
        }
        if let old = accessedURL, old != url { old.stopAccessingSecurityScopedResource() }
        accessedURL = url
        do {
            let bm = try url.bookmarkData(options: [], includingResourceValuesForKeys: nil, relativeTo: nil)
            UserDefaults.standard.set(bm, forKey: TeleVaultNativePlugin.bookmarkKey)
        } catch {
            r(FlutterError(code: "BOOKMARK_FAILED", message: error.localizedDescription, details: nil))
            return
        }
        r(["path": url.path, "name": url.lastPathComponent])
    }

    public func documentPickerWasCancelled(_ controller: UIDocumentPickerViewController) {
        pickResult?(nil)
        pickResult = nil
    }

    private func resolveFolder() -> [String: Any]? {
        if let u = accessedURL { return ["path": u.path, "name": u.lastPathComponent] }
        guard let data = UserDefaults.standard.data(forKey: TeleVaultNativePlugin.bookmarkKey) else { return nil }
        var stale = false
        guard let url = try? URL(resolvingBookmarkData: data, options: [], relativeTo: nil, bookmarkDataIsStale: &stale) else {
            return ["error": "UNAVAILABLE"]
        }
        guard url.startAccessingSecurityScopedResource() else { return ["error": "ACCESS_DENIED"] }
        if stale, let fresh = try? url.bookmarkData(options: [], includingResourceValuesForKeys: nil, relativeTo: nil) {
            UserDefaults.standard.set(fresh, forKey: TeleVaultNativePlugin.bookmarkKey)
        }
        accessedURL = url
        return ["path": url.path, "name": url.lastPathComponent]
    }

    private func endBackground() {
        if bgTask != .invalid {
            UIApplication.shared.endBackgroundTask(bgTask)
            bgTask = .invalid
        }
    }
}
