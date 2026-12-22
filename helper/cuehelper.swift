// cue-helper: native macOS capture + vision services for the Cue app.
// Commands (JSON on stdout, one object per line):
//   list
//   serve   (warm screenshot service; see runServe)
//   screenshot --target display:ID|window:ID|area:ID:x:y:w:h --out FILE.png
//   ocr --target display:ID|window:ID|area:ID:x:y:w:h
//          (Apple Vision text recognition; {"event":"ocr","text":"..."})
//   record --target ... --out DIR [--camera ID] [--mic ID] [--system-audio] [--keys] [--fps N]
//          (--keys logs key presses into cursor.json's "keys"; never while a secure field has focus)
//          (stop by writing "stop\n" to stdin or sending SIGINT)
//   phone-watch   (connected iPhones/iPads as they come and go; see runPhoneWatch)
//          screenshot and record also take --target phone:UNIQUE_ID
//   segment --in CAMERA.mp4 --out MASK.bin
//          (stdin: "pause", "resume", "stop"; or SIGINT to stop)
//   camera-preview --camera ID --out FILE.png   (single still)
//   transcribe --in AUDIO [--locale en-US]
//          (on-device speech to text; {"event":"progress","fraction":F} while working, then
//          {"event":"transcript","locale":"en-US","words":[{"text","start","end"},...]})
//   listen [--mic ID] [--locale ID] [--hint "words"]   (live microphone transcription until stdin closes;
//          {"event":"heard","text","final"} and {"event":"level","level"}; see runListen)
//   camera-stream --camera ID [--size N]        (binary frames on stdout until stdin closes:
//          "RCAM" u32le side, then side*side*4 BGRA bytes; square, mirrored)
import AVFoundation
import CoreMediaIO
import AppKit
import Carbon
import CoreImage
import CoreMedia
import Foundation
import ScreenCaptureKit
import Speech
import VideoToolbox
import Vision
import WebKit

/// Diagnostic breadcrumbs for OCR, intentionally excluding recognized text.
func logOcr(_ message: String) {
    let dir = FileManager.default.homeDirectoryForCurrentUser
        .appendingPathComponent("Library/Logs/Cue", isDirectory: true)
    let file = dir.appendingPathComponent("ocr-debug.log")
    try? FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
    if !FileManager.default.fileExists(atPath: file.path) {
        FileManager.default.createFile(atPath: file.path, contents: nil)
    }
    guard let handle = try? FileHandle(forWritingTo: file) else { return }
    defer { try? handle.close() }
    try? handle.seekToEnd()
    let ms = Int(Date().timeIntervalSince1970 * 1000)
    let line = "\(ms) helper: \(message)\n"
    try? handle.write(contentsOf: Data(line.utf8))
}


func emit(_ obj: [String: Any]) {
    if let d = try? JSONSerialization.data(withJSONObject: obj, options: []),
        let s = String(data: d, encoding: .utf8)
    {
        // This helper's long-lived `serve` mode talks to Cue over a pipe. `print` may buffer
        // when stdout isn't a terminal, leaving the app blocked in read_line waiting for replies.
        FileHandle.standardOutput.write(Data((s + "\n").utf8))
    }
}

func fail(_ msg: String) -> Never {
    emit(["event": "error", "message": msg])
    exit(1)
}

func arg(_ name: String) -> String? {
    let a = CommandLine.arguments
    guard let i = a.firstIndex(of: name), i + 1 < a.count else { return nil }
    return a[i + 1]
}
func flag(_ name: String) -> Bool { CommandLine.arguments.contains(name) }

func now() -> Double { ProcessInfo.processInfo.systemUptime }

// MARK: - list

func cameraDevices() -> [AVCaptureDevice] {
    let d = AVCaptureDevice.DiscoverySession(
        deviceTypes: [.builtInWideAngleCamera, .external, .continuityCamera, .deskViewCamera],
        mediaType: .video, position: .unspecified)
    return d.devices
}
func micDevices() -> [AVCaptureDevice] {
    AVCaptureDevice.DiscoverySession(
        deviceTypes: [.microphone, .external], mediaType: .audio, position: .unspecified
    ).devices
}

func runList() async {
    do {
        let content = try await SCShareableContent.excludingDesktopWindows(
            true, onScreenWindowsOnly: true)
        let displays = content.displays.map { d -> [String: Any] in
            let scale = NSScreen.screens.first(where: {
                ($0.deviceDescription[NSDeviceDescriptionKey("NSScreenNumber")] as? CGDirectDisplayID) == d.displayID
            })?.backingScaleFactor ?? 2
            return [
                "id": Int(d.displayID), "width": d.width, "height": d.height,
                "x": d.frame.origin.x, "y": d.frame.origin.y, "scale": scale,
            ]
        }
        let cams = cameraDevices().map { ["id": $0.uniqueID, "name": $0.localizedName] }
        let mics = micDevices().map { ["id": $0.uniqueID, "name": $0.localizedName] }
        emit(["event": "list", "displays": displays, "cameras": cams, "mics": mics])
    } catch {
        fail("Could not list capture targets: \(error.localizedDescription). Grant Screen Recording permission in System Settings > Privacy & Security.")
    }
}

// MARK: - targets

struct Target {
    var filter: SCContentFilter
    /// Apps left out of the capture (Cue itself when recording).
    var excludedApps: Int = 0
    var width: Int
    var height: Int
    var sourceRect: CGRect?
    var displayId: CGDirectDisplayID
    var scale: CGFloat
    /// Origin of the captured region in global points (top-left), for cursor mapping.
    var origin: CGPoint
    var sizePoints: CGSize
    /// Audio (system + mic) comes from a separate stream with this filter when set, so the
    /// video filter can be narrower than the set of apps whose sound is recorded.
    var audioFilter: SCContentFilter? = nil
    /// Window recordings: paint out the sharing pill macOS draws into the title bar.
    var masksSharingPill = false
}

/// The app that launched us (Cue). Recordings exclude its windows: HUD, camera bubble, countdown.
/// Looked up among all apps: when recording starts Cue may have no window on screen yet, and
/// an on-screen-only query would then leave it out (and its HUD would end up in the video).
func parentApp() async -> [SCRunningApplication] {
    let ppid = getppid()
    let bundle = NSRunningApplication(processIdentifier: ppid)?.bundleIdentifier
    guard
        let all = try? await SCShareableContent.excludingDesktopWindows(
            false, onScreenWindowsOnly: false)
    else { return [] }
    return all.applications.filter {
        $0.processID == ppid || (bundle != nil && $0.bundleIdentifier == bundle)
    }
}

struct HelperError: Error { let message: String }

func resolveTarget(_ spec: String, excludeParent: Bool = false) async -> Target {
    // Both lookups enumerate the window server; run them side by side.
    async let ours = excludeParent ? parentApp() : []
    let content: SCShareableContent
    do {
        content = try await SCShareableContent.excludingDesktopWindows(true, onScreenWindowsOnly: true)
    } catch {
        fail("Screen Recording permission missing: \(error.localizedDescription)")
    }
    do {
        return try makeTarget(spec, content: content, ours: await ours, excludeParent: excludeParent)
    } catch let e as HelperError {
        fail(e.message)
    } catch {
        fail(error.localizedDescription)
    }
}

func makeTarget(
    _ spec: String, content: SCShareableContent, ours: [SCRunningApplication], excludeParent: Bool
) throws -> Target {
    let parts = spec.split(separator: ":").map(String.init)
    func scaleFor(_ id: CGDirectDisplayID) -> CGFloat {
        NSScreen.screens.first(where: {
            ($0.deviceDescription[NSDeviceDescriptionKey("NSScreenNumber")] as? CGDirectDisplayID) == id
        })?.backingScaleFactor ?? 2
    }
    switch parts.first {
    case "display":
        guard parts.count == 2, let id = UInt32(parts[1]),
            let d = content.displays.first(where: { $0.displayID == id })
        else { throw HelperError(message: "Unknown display in target '\(spec)'.") }
        let s = scaleFor(d.displayID)
        return Target(
            filter: excludeParent
                ? SCContentFilter(display: d, excludingApplications: ours, exceptingWindows: [])
                : SCContentFilter(display: d, excludingWindows: []),
            excludedApps: ours.count,
            width: Int(CGFloat(d.width) * s), height: Int(CGFloat(d.height) * s), sourceRect: nil,
            displayId: d.displayID, scale: s, origin: d.frame.origin,
            sizePoints: CGSize(width: d.width, height: d.height))
    case "window":
        guard parts.count == 2, let id = UInt32(parts[1]),
            let w = content.windows.first(where: { $0.windowID == id })
        else { throw HelperError(message: "Unknown window in target '\(spec)'. It may have been closed.") }
        let display = content.displays.first(where: { $0.frame.intersects(w.frame) }) ?? content.displays[0]
        let s = scaleFor(display.displayID)
        var t = Target(
            filter: SCContentFilter(desktopIndependentWindow: w),
            width: Int(w.frame.width * s), height: Int(w.frame.height * s), sourceRect: nil,
            displayId: display.displayID, scale: s, origin: w.frame.origin, sizePoints: w.frame.size)
        if excludeParent {
            // Recording: the window's own surface, so it stays in frame and alone however it
            // is covered or moved (other windows, Mission Control, Cue's HUD). macOS draws a
            // purple "sharing" pill into a captured window's title bar; frames get it painted
            // out. Audio comes from all apps but Cue on its own stream; the window filter
            // alone would limit it to the window's app.
            t.excludedApps = ours.count
            t.audioFilter = SCContentFilter(display: display, excludingApplications: ours, exceptingWindows: [])
            t.masksSharingPill = true
        }
        return t
    case "area":
        guard parts.count == 6, let id = UInt32(parts[1]),
            let x = Double(parts[2]), let y = Double(parts[3]), let w = Double(parts[4]),
            let h = Double(parts[5]), let d = content.displays.first(where: { $0.displayID == id })
        else { throw HelperError(message: "Bad area target '\(spec)'. Expected area:DISPLAY:x:y:w:h.") }
        return areaTarget(
            d, x: x, y: y, w: w, h: h, scale: scaleFor(d.displayID),
            ours: excludeParent ? ours : nil)
    default:
        throw HelperError(message: "Unknown target '\(spec)'.")
    }
}

/// A region of display `d` in display-local points. `ours`, when set, are apps left out of
/// the capture (Cue itself while recording).
func areaTarget(
    _ d: SCDisplay, x: Double, y: Double, w: Double, h: Double, scale s: CGFloat,
    ours: [SCRunningApplication]?
) -> Target {
    // Snap to whole points, and to an even pixel size. A fractional or odd-sized source
    // rect makes ScreenCaptureKit letterbox the content, leaving transparent (or, in
    // video, black) columns along the edge.
    let rx = x.rounded(.down), ry = y.rounded(.down)
    var rw = (x + w).rounded() - rx, rh = (y + h).rounded() - ry
    if Int(rw * s) % 2 != 0 { rw -= 1 }
    if Int(rh * s) % 2 != 0 { rh -= 1 }
    rw = max(rw, 2); rh = max(rh, 2)
    return Target(
        filter: ours.map { SCContentFilter(display: d, excludingApplications: $0, exceptingWindows: []) }
            ?? SCContentFilter(display: d, excludingWindows: []),
        excludedApps: ours?.count ?? 0,
        width: Int(rw * s), height: Int(rh * s),
        sourceRect: CGRect(x: rx, y: ry, width: rw, height: rh), displayId: d.displayID, scale: s,
        origin: CGPoint(x: d.frame.origin.x + rx, y: d.frame.origin.y + ry),
        sizePoints: CGSize(width: rw, height: rh))
}

func streamConfig(_ t: Target, fps: Int, forRecording: Bool = false) -> SCStreamConfiguration {
    let c = SCStreamConfiguration()
    c.width = t.width & ~1
    c.height = t.height & ~1
    if let r = t.sourceRect { c.sourceRect = r }
    c.showsCursor = false  // the editor draws its own cursor from cursor.json
    c.minimumFrameInterval = CMTime(value: 1, timescale: CMTimeScale(fps))
    if forRecording && !t.masksSharingPill {
        // Native NV12 (420v): 2.67x less memory bandwidth than BGRA and zero-copy from
        // WindowServer's hardware compositor straight into VideoToolbox's HEVC encoder.
        c.pixelFormat = kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange
        c.colorMatrix = kCVImageBufferYCbCrMatrix_ITU_R_709_2
        c.colorSpaceName = CGColorSpace.sRGB
        c.queueDepth = 3
    } else {
        c.pixelFormat = kCVPixelFormatType_32BGRA
        c.queueDepth = forRecording ? 3 : 1
    }
    return c
}

/// Replaces the purple "sharing" pill macOS draws over a captured window's traffic lights:
/// paints it with the title bar colour beside it, then redraws the traffic lights it hid.
/// Looks for the pill's purple in the top-left corner (its position follows the window's
/// traffic lights) and leaves the frame alone when absent.
func maskSharingPill(_ pb: CVPixelBuffer, pointsWide: CGFloat) {
    guard CVPixelBufferGetPixelFormatType(pb) == kCVPixelFormatType_32BGRA,
        CVPixelBufferLockBaseAddress(pb, []) == kCVReturnSuccess
    else { return }
    defer { CVPixelBufferUnlockBaseAddress(pb, []) }
    guard let base = CVPixelBufferGetBaseAddress(pb)?.assumingMemoryBound(to: UInt8.self) else { return }
    let w = CVPixelBufferGetWidth(pb), h = CVPixelBufferGetHeight(pb)
    let row = CVPixelBufferGetBytesPerRow(pb)
    let s = pointsWide > 0 ? max(1, CGFloat(w) / pointsWide) : 2
    func px(_ v: CGFloat) -> Int { Int((v * s).rounded()) }
    let sw = min(w, px(160)), sh = min(h, px(64))
    func purple(_ o: Int) -> Bool {
        let b = Int(base[o]), g = Int(base[o + 1]), r = Int(base[o + 2])
        return b > 170 && b - g > 70 && r > g
    }
    var minX = Int.max, minY = Int.max, maxX = -1, maxY = -1, n = 0
    for y in 0..<sh {
        for x in 0..<sw where purple(y * row + x * 4) {
            minX = min(minX, x); maxX = max(maxX, x)
            minY = min(minY, y); maxY = max(maxY, y)
            n += 1
        }
    }
    // A pill is ~66x20 pt; ignore stray purple pixels (an icon, a cursor, content).
    guard n > px(20) * px(8), maxX - minX >= px(30), maxY - minY >= px(10) else { return }
    let pad = px(3)
    let x0 = max(0, minX - pad), x1 = min(w - 1, maxX + pad)
    let y0 = max(0, minY - pad), y1 = min(h - 1, maxY + pad)
    // Title bar colour just left of the pill (or right, when the pill hugs the edge).
    let sx = x0 >= px(2) ? x0 - px(2) : min(w - 1, x1 + px(2))
    let so = ((y0 + y1) / 2) * row + sx * 4
    let fill = (base[so], base[so + 1], base[so + 2], base[so + 3])
    for y in y0...y1 {
        for x in x0...x1 {
            let o = y * row + x * 4
            if base[o + 3] == 0 { continue }  // keep the window's transparent corner
            base[o] = fill.0; base[o + 1] = fill.1; base[o + 2] = fill.2; base[o + 3] = fill.3
        }
    }
    // The pill wraps the three buttons (12 pt wide, 20 pt apart), so centre them on it.
    let cx = CGFloat(minX + maxX) / 2, cy = CGFloat(minY + maxY) / 2
    let r = 6 * s
    // Close, minimise, zoom as (b, g, r).
    let colors: [(CGFloat, CGFloat, CGFloat)] = [(0x57, 0x5F, 0xFF), (0x2E, 0xBC, 0xFE), (0x3F, 0xC8, 0x28)]
    for (i, c) in colors.enumerated() {
        let bx = cx + CGFloat(i - 1) * 20 * s
        let xa = max(0, Int(bx - r - 1)), xb = min(w - 1, Int(bx + r + 1))
        let ya = max(0, Int(cy - r - 1)), yb = min(h - 1, Int(cy + r + 1))
        guard xa <= xb, ya <= yb else { continue }
        for y in ya...yb {
            for x in xa...xb {
                let d = hypot(CGFloat(x) + 0.5 - bx, CGFloat(y) + 0.5 - cy)
                // Anti-aliased edge: full inside, fading over the last pixel.
                let a = min(1, max(0, r + 0.5 - d))
                if a <= 0 { continue }
                let o = y * row + x * 4
                func mix(_ dst: UInt8, _ src: CGFloat) -> UInt8 {
                    UInt8((CGFloat(dst) * (1 - a) + src * a).rounded())
                }
                base[o] = mix(base[o], c.0); base[o + 1] = mix(base[o + 1], c.1); base[o + 2] = mix(base[o + 2], c.2)
            }
        }
    }
}

// MARK: - screenshot

func runScreenshot() async {
    guard let spec = arg("--target"), let out = arg("--out") else { fail("screenshot needs --target and --out") }
    if spec.hasPrefix("phone:") { return await runPhoneScreenshot(String(spec.dropFirst(6)), out: out) }
    let t = await resolveTarget(spec)
    do {
        let (w, h) = try await shoot(t, to: out)
        emit(["event": "screenshot", "path": out, "width": w, "height": h])
    } catch {
        fail("Screenshot failed: \(error.localizedDescription)")
    }
}

func captureCGImage(_ t: Target) async throws -> CGImage {
    try await SCScreenshotManager.captureImage(
        contentFilter: t.filter, configuration: streamConfig(t, fps: 1))
}

func shoot(_ t: Target, to out: String) async throws -> (Int, Int) {
    let img = try await captureCGImage(t)
    try writePNG(img, to: out)
    return (img.width, img.height)
}

/// Scale a small crop so Vision has enough pixels. Large regions are left alone.
func upscaleForOCR(_ img: CGImage) -> CGImage {
    let minSide = min(img.width, img.height)
    guard minSide > 0, minSide < 96 else { return img }
    let scale = min(3, Int((96.0 / Double(minSide)).rounded(.up)))
    guard scale > 1 else { return img }
    let w = img.width * scale
    let h = img.height * scale
    let cs = img.colorSpace ?? CGColorSpace(name: CGColorSpace.sRGB) ?? CGColorSpaceCreateDeviceRGB()
    guard let ctx = CGContext(
        data: nil, width: w, height: h, bitsPerComponent: 8, bytesPerRow: 0, space: cs,
        bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)
    else { return img }
    ctx.interpolationQuality = .high
    ctx.draw(img, in: CGRect(x: 0, y: 0, width: w, height: h))
    return ctx.makeImage() ?? img
}

/// Vision boxes are normalized with a bottom-left origin. Group fragments on one line, then
/// stack lines top to bottom.
func orderedText(_ observations: [VNRecognizedTextObservation]) -> String {
    struct Piece { let text: String; let box: CGRect }
    let pieces: [Piece] = observations.compactMap { obs in
        guard let raw = obs.topCandidates(1).first?.string else { return nil }
        let s = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !s.isEmpty else { return nil }
        return Piece(text: s, box: obs.boundingBox)
    }
    guard !pieces.isEmpty else { return "" }
    let heights = pieces.map(\.box.height).sorted()
    let median = heights[heights.count / 2]
    let tol = max(median * 0.6, 0.004)
    let sorted = pieces.sorted { a, b in
        if abs(a.box.midY - b.box.midY) > tol { return a.box.midY > b.box.midY }
        return a.box.minX < b.box.minX
    }
    var rows: [[Piece]] = []
    for p in sorted {
        if let i = rows.indices.last, let anchor = rows[i].first, abs(anchor.box.midY - p.box.midY) <= tol {
            rows[i].append(p)
        } else {
            rows.append([p])
        }
    }
    return rows.map { row in
        row.sorted { $0.box.minX < $1.box.minX }.map(\.text).joined(separator: " ")
    }.joined(separator: "\n")
}

func recognizeText(in img: CGImage, level: VNRequestTextRecognitionLevel = .accurate) throws -> String {
    logOcr("Vision \(level == .fast ? "fast" : "accurate") request configured for image \(img.width)x\(img.height)")
    let request = VNRecognizeTextRequest()
    request.recognitionLevel = level
    request.usesLanguageCorrection = false
    // Name the languages instead of letting Vision detect them: detection adds a pass over the
    // image and can mislabel short crops.
    request.recognitionLanguages = ocrLanguages
    let handler = VNImageRequestHandler(cgImage: upscaleForOCR(img), options: [:])
    logOcr("Vision handler perform started")
    try handler.perform([request])
    let observations = request.results ?? []
    logOcr("Vision handler perform returned with \(observations.count) observations")
    let text = orderedText(observations)
    logOcr("Vision text ordering completed with \(text.utf8.count) bytes")
    return text
}

/// The user's languages that Vision can read, so a French or German Mac still works.
let ocrLanguages: [String] = {
    let probe = VNRecognizeTextRequest()
    probe.recognitionLevel = .accurate
    let supported = (try? probe.supportedRecognitionLanguages()) ?? []
    guard !supported.isEmpty else { return ["en-US"] }
    var picked: [String] = []
    for language in Locale.preferredLanguages {
        if supported.contains(language) {
            picked.append(language)
        } else if let base = language.split(separator: "-").first,
            // "en-IN" isn't listed but "en-US" is; take the same language when it is.
            let sameLanguage = supported.first(where: { $0.hasPrefix(base + "-") })
        {
            picked.append(sameLanguage)
        }
    }
    return picked.isEmpty ? ["en-US"] : Array(picked.prefix(3))
}()


/// A blank image: enough for Vision to load its whole text pipeline.
func blankImage() -> CGImage? {
    let side = 16
    let cs = CGColorSpace(name: CGColorSpace.sRGB) ?? CGColorSpaceCreateDeviceRGB()
    return CGContext(
        data: nil, width: side, height: side, bitsPerComponent: 8, bytesPerRow: 0, space: cs,
        bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)?.makeImage()
}

/// `cue-helper warm-vision`: load the `.accurate` text model, then exit.
func runWarmVision() {
    if let img = blankImage() { _ = try? recognizeText(in: img) }
}

/// Run `cue-helper warm-vision` and wait for it to exit.
func warmVisionInChild() async {
    guard let exe = Bundle.main.executableURL else { return }
    let p = Process()
    p.executableURL = exe
    p.arguments = ["warm-vision"]
    p.standardOutput = FileHandle.nullDevice
    p.standardError = FileHandle.nullDevice
    await withCheckedContinuation { (cont: CheckedContinuation<Void, Never>) in
        p.terminationHandler = { _ in cont.resume() }
        do { try p.run() } catch {
            logOcr("could not start warm-vision child: \(error.localizedDescription)")
            p.terminationHandler = nil
            cont.resume()
        }
    }
}

/// How often the service touches the accurate model so macOS doesn't evict it. Eviction was
/// measured at one to two idle minutes.
let visionKeepAliveSeconds: UInt64 = 30

/// Stop keeping the Vision model warm after this many idle seconds so it never pins
/// hundreds of MB of RAM or wakes the Neural Engine during screen recordings.
let visionIdleEvictSeconds: Double = 300

/// macOS loads the `.accurate` text model lazily and evicts it after a minute or two idle;
/// reloading takes 30 s or more, then requests take tens of milliseconds. While it loads, every
/// other Vision request in the same process (`.fast` included) waits behind it, but other processes
/// don't. So a child process pays for the load; until it's done the service reads with `.fast`.
/// Once the model is cached system-wide, the service loads it itself (quick) and keeps it warm
/// only while OCR is actively being used.
func warmVision(_ reader: TextReader) async {
    guard let img = blankImage() else {
        await reader.endWarmup()
        return
    }
    let t0 = now()
    logOcr("Vision warm-up started in child process")
    await warmVisionInChild()
    logOcr(String(format: "Vision child warm-up finished in %.2fs", now() - t0))
    while await reader.shouldKeepWarm() {
        let t = now()
        _ = try? await reader.read(img, level: .accurate)
        let took = now() - t
        if took > 1 { logOcr(String(format: "Vision accurate model reload took %.2fs", took)) }
        await reader.markAccurateReady()
        try? await Task.sleep(nanoseconds: visionKeepAliveSeconds * 1_000_000_000)
    }
    await reader.endWarmup()
}

/// Serialize Vision calls because overlapping requests can fail with CRImageReaderError and
/// poison later requests in the process.
actor TextReader {
    private var accurateReady = false
    private var warmupStarted = false
    private var lastUsed: Double = 0

    func markAccurateReady() {
        if !accurateReady { logOcr("Vision accurate model ready") }
        accurateReady = true
    }

    func shouldKeepWarm() -> Bool {
        lastUsed > 0 && (now() - lastUsed) < visionIdleEvictSeconds
    }

    func endWarmup() {
        warmupStarted = false
        accurateReady = false
    }

    /// Accurate once the model is loaded, fast before that. Starts lazy warm-up on first OCR use.
    func readBest(_ img: CGImage) throws -> String {
        lastUsed = now()
        if !warmupStarted {
            warmupStarted = true
            Task { await warmVision(self) }
        }
        return try read(img, level: accurateReady ? .accurate : .fast)
    }

    func read(_ img: CGImage, level: VNRequestTextRecognitionLevel) throws -> String {
        logOcr("Vision actor entered read")
        return try recognizeText(in: img, level: level)
    }
}
/// Vision reports failures as CoreRecognition errors whose descriptions are just a domain and a
/// number. Say what it means and what to do instead.
func textFailure(_ error: Error) -> String {
    if (error as NSError).domain.contains("CRImageReaderError") {
        return "Text recognition failed. macOS's text engine stopped responding; try the capture again."
    }
    return "Text recognition failed: \(error.localizedDescription)"
}

func runOcr() async {
    guard let spec = arg("--target") else { fail("ocr needs --target") }
    let t = await resolveTarget(spec)
    do {
        let img = try await captureCGImage(t)
        // A fresh process almost always finds the accurate model evicted (30 s+ to reload).
        let text = try recognizeText(in: img, level: .fast)
        emit(["event": "ocr", "text": text])
    } catch let e as HelperError {
        fail(e.message)
    } catch {
        fail(textFailure(error))
    }
}

// MARK: - serve

/// Shareable content kept warm between requests, so a screenshot skips the window-server
/// enumeration. Concurrent callers share one in-flight refresh.
actor ContentCache {
    var content: SCShareableContent?
    var at: Double = 0
    var pending: Task<SCShareableContent?, Never>?

    func refresh() async -> SCShareableContent? {
        if let p = pending { return await p.value }
        let p = Task { try? await SCShareableContent.excludingDesktopWindows(true, onScreenWindowsOnly: true) }
        pending = p
        let c = await p.value
        pending = nil
        if let c { content = c; at = now() }
        return c
    }

    func get(maxAge: Double) async -> SCShareableContent? {
        if let p = pending { return await p.value }
        if let c = content, now() - at < maxAge { return c }
        return await refresh()
    }
}

/// Long-lived screenshot service. stdin: one JSON request per line,
///   {"cmd":"warm"}                                   refresh the cached content (no reply)
///   {"id":N,"cmd":"screenshot","target":SPEC,"out":FILE}
///   {"id":N,"cmd":"ocr","target":SPEC}
/// stdout: {"id":N,"event":"screenshot","width":W,"height":H}
///      or {"id":N,"event":"ocr","text":"..."}
///      or {"id":N,"event":"error","message":M}.
/// Exits when stdin closes (Cue quit).
func cachedTarget(_ spec: String, cache: ContentCache) async throws -> Target {
    if let c = await cache.get(maxAge: 30),
        let hit = try? makeTarget(spec, content: c, ours: [], excludeParent: false)
    {
        return hit
    }
    guard let c = await cache.refresh() else {
        throw HelperError(message: "Screen Recording permission missing. Grant it to Cue in System Settings > Privacy & Security.")
    }
    return try makeTarget(spec, content: c, ours: [], excludeParent: false)
}

func runServe() async {
    logOcr("service started")
    let cache = ContentCache()
    let reader = TextReader()
    Task { _ = await cache.refresh() }
    do {
        for try await line in FileHandle.standardInput.bytes.lines {
            guard let data = line.data(using: .utf8),
                let req = try? JSONSerialization.jsonObject(with: data) as? [String: Any]
            else { continue }
            let id = req["id"] as? Int ?? 0
            switch req["cmd"] as? String {
            case "warm":
                Task { _ = await cache.refresh() }
            case "screenshot":
                guard let spec = req["target"] as? String, let out = req["out"] as? String else {
                    emit(["id": id, "event": "error", "message": "screenshot needs target and out"])
                    continue
                }
                do {
                    let t = try await cachedTarget(spec, cache: cache)
                    let (w, h) = try await shoot(t, to: out)
                    emit(["id": id, "event": "screenshot", "path": out, "width": w, "height": h])
                } catch let e as HelperError {
                    emit(["id": id, "event": "error", "message": e.message])
                } catch {
                    emit(["id": id, "event": "error", "message": "Screenshot failed: \(error.localizedDescription)"])
                }
            case "ocr":
                logOcr("received OCR request id=\(id)")
                guard let spec = req["target"] as? String else {
                    emit(["id": id, "event": "error", "message": "ocr needs target"])
                    continue
                }
                do {
                    logOcr("resolving OCR target")
                    let t = try await cachedTarget(spec, cache: cache)
                    logOcr("OCR target resolved; capturing image")
                    let img = try await captureCGImage(t)
                    logOcr("screen image captured \(img.width)x\(img.height); starting Vision")
                    let text = try await reader.readBest(img)
                    logOcr("Vision completed with \(text.utf8.count) bytes")
                    emit(["id": id, "event": "ocr", "text": text])
                } catch let e as HelperError {
                    logOcr("OCR helper error: \(e.message)")
                    emit(["id": id, "event": "error", "message": e.message])
                } catch {
                    logOcr("OCR Vision/capture error: \(error.localizedDescription)")
                    emit(["id": id, "event": "error", "message": textFailure(error)])
                }
            default:
                emit(["id": id, "event": "error", "message": "Unknown request."])
            }
        }
    } catch {}
}

// MARK: - record

// Keep samples contiguous while recording. The field names are the existing
// cursor.json format shared with the editor and older captures.
struct CursorLog: Encodable {
    struct Meta: Encodable {
        let width, height: Int
        let scale: CGFloat
        let fps: Int
        let points_w, points_h: CGFloat
        let camera_offset: Double
        let has_camera, has_system_audio, has_mic: Bool
    }

    struct Pointer: Encodable {
        enum Kind: String, Encodable { case move, down, up }
        var t: Double
        let x, y: Double
        let k: Kind
        let b: Int
    }

    struct Key: Encodable {
        enum Kind: String, Encodable { case down, up }
        var t: Double
        let k: Kind
        let code: UInt16
        let key: String?
        let mods: [String]?
    }

    let meta: Meta
    let events: [Pointer]
    let keys: [Key]?
    let keys_access: Bool?
}

func writeAll(fd: Int32, ptr: UnsafeRawPointer, count: Int) -> Bool {
    var sent = 0
    while sent < count {
        let n = Darwin.write(fd, ptr.advanced(by: sent), count - sent)
        if n > 0 {
            sent += n
        } else if n < 0 && errno == EINTR {
            continue
        } else {
            return false
        }
    }
    return true
}

func connectUnixSocket(_ path: String) -> Int32? {
    let fd = socket(AF_UNIX, SOCK_STREAM, 0)
    guard fd >= 0 else { return nil }
    var noSigPipe: Int32 = 1
    setsockopt(fd, SOL_SOCKET, SO_NOSIGPIPE, &noSigPipe, socklen_t(MemoryLayout<Int32>.size))
    var addr = sockaddr_un()
    addr.sun_family = sa_family_t(AF_UNIX)
    let maxLen = MemoryLayout.size(ofValue: addr.sun_path)
    let bytes = Array(path.utf8)
    guard bytes.count < maxLen else {
        Darwin.close(fd)
        return nil
    }
    withUnsafeMutableBytes(of: &addr.sun_path) { raw in
        for (i, b) in bytes.enumerated() { raw[i] = b }
        raw[bytes.count] = 0
    }
    let addrLen = socklen_t(MemoryLayout<sockaddr_un>.size)
    let rc = withUnsafePointer(to: &addr) { ptr in
        ptr.withMemoryRebound(to: sockaddr.self, capacity: 1) { sa in
            connect(fd, sa, addrLen)
        }
    }
    guard rc == 0 else {
        Darwin.close(fd)
        return nil
    }
    return fd
}

/// Streams throttled, square, mirrored BGRA preview frames ("RCAM" + u32le side + pixels)
/// on a low-priority utility queue without ever blocking video capture or allocating per frame.
final class CameraPreviewPump {
    let side: Int
    let minInterval: Double
    let fd: Int32
    let ownsFd: Bool
    let queue = DispatchQueue(label: "cam.preview.pump", qos: .utility)
    let ctx = CIContext(options: [
        .workingColorSpace: NSNull(),
        .outputColorSpace: NSNull(),
        .cacheIntermediates: false,
    ])
    var frameBuf: [UInt8]
    let lock = NSLock()
    var busy = false
    var closed = false
    var lastSent: Double = 0

    init(fd: Int32, ownsFd: Bool, side: Int, maxFps: Double) {
        signal(SIGPIPE, SIG_IGN)
        self.fd = fd
        self.ownsFd = ownsFd
        self.side = side
        self.minInterval = 1.0 / max(1.0, maxFps)
        var buf = [UInt8](repeating: 0, count: 8 + side * side * 4)
        buf[0] = 0x52  // 'R'
        buf[1] = 0x43  // 'C'
        buf[2] = 0x41  // 'A'
        buf[3] = 0x4D  // 'M'
        let le = UInt32(side).littleEndian
        buf[4] = UInt8(le & 0xff)
        buf[5] = UInt8((le >> 8) & 0xff)
        buf[6] = UInt8((le >> 16) & 0xff)
        buf[7] = UInt8((le >> 24) & 0xff)
        self.frameBuf = buf
    }

    func submit(_ pb: CVPixelBuffer) {
        let t = now()
        lock.lock()
        if closed || busy || (t - lastSent) < minInterval {
            lock.unlock()
            return
        }
        busy = true
        lastSent = t
        lock.unlock()

        queue.async { [self] in
            var ok = true
            autoreleasepool {
                var ci = CIImage(cvPixelBuffer: pb)
                let e = ci.extent
                let s = min(e.width, e.height)
                guard s > 0 else { return }
                ci = ci.cropped(to: CGRect(x: e.midX - s / 2, y: e.midY - s / 2, width: s, height: s))
                ci = ci.transformed(by: CGAffineTransform(translationX: -ci.extent.minX, y: -ci.extent.minY))
                let k = CGFloat(side) / s
                ci = ci.transformed(by: CGAffineTransform(a: -k, b: 0, c: 0, d: k, tx: CGFloat(side), ty: 0))
                let bounds = CGRect(x: 0, y: 0, width: side, height: side)
                frameBuf.withUnsafeMutableBytes { raw in
                    guard let base = raw.baseAddress else { return }
                    ctx.render(
                        ci, toBitmap: base.advanced(by: 8), rowBytes: side * 4,
                        bounds: bounds, format: .BGRA8, colorSpace: nil)
                    ok = writeAll(fd: fd, ptr: base, count: frameBuf.count)
                }
            }
            lock.lock()
            busy = false
            if !ok && !closed {
                closed = true
                if ownsFd { Darwin.close(fd) }
            }
            lock.unlock()
        }
    }

    func close() {
        lock.lock()
        let shouldClose = !closed && ownsFd
        closed = true
        lock.unlock()
        if shouldClose {
            // Unblock any in-flight write before draining the queue and closing the descriptor.
            Darwin.shutdown(fd, SHUT_RDWR)
            queue.sync { Darwin.close(fd) }
        }
    }
}

func inputTapCallback(
    _ proxy: CGEventTapProxy, _ type: CGEventType, _ event: CGEvent, _ refcon: UnsafeMutableRawPointer?
) -> Unmanaged<CGEvent>? {
    guard let refcon else { return Unmanaged.passUnretained(event) }
    let monitor = Unmanaged<InputMonitor>.fromOpaque(refcon).takeUnretainedValue()
    monitor.handleTapEvent(type: type, event: event)
    return Unmanaged.passUnretained(event)
}

/// Passive, event-driven cursor and keyboard monitor backed by a `.listenOnly` CGEventTap on
/// its own CFRunLoop thread. Produces zero WindowServer polling when idle; falls back to a
/// low-priority 60 Hz timer only if macOS refuses tap creation.
final class InputMonitor {
    let origin: CGPoint
    let wantKeys: Bool
    let keysGranted: Bool
    let keyLabels: [UInt16: String]
    let pauseState: () -> (paused: Bool, offset: Double)

    let lock = NSLock()
    var events: [CursorLog.Pointer] = []
    var keyEvents: [CursorLog.Key] = []
    var keysDown = Set<UInt16>()
    var lastMoveTime: Double = 0
    var lastLoc = CGPoint(x: -1, y: -1)
    var lastLeft = false
    var lastRight = false

    private var tap: CFMachPort?
    private var runLoop: CFRunLoop?
    private let threadDone = DispatchSemaphore(value: 0)
    private var fallbackTimer: DispatchSourceTimer?
    private var fallbackQueue: DispatchQueue?

    init(
        origin: CGPoint, wantKeys: Bool, keysGranted: Bool, keyLabels: [UInt16: String],
        pauseState: @escaping () -> (paused: Bool, offset: Double)
    ) {
        self.origin = origin
        self.wantKeys = wantKeys
        self.keysGranted = keysGranted
        self.keyLabels = keyLabels
        self.pauseState = pauseState
    }

    func start() {
        func bit(_ t: CGEventType) -> CGEventMask { CGEventMask(1) << t.rawValue }
        var mask: CGEventMask = 0
        for t: CGEventType in [
            .mouseMoved, .leftMouseDragged, .rightMouseDragged, .otherMouseDragged,
            .leftMouseDown, .leftMouseUp, .rightMouseDown, .rightMouseUp,
        ] {
            mask |= bit(t)
        }
        if wantKeys && keysGranted {
            mask |= bit(.keyDown) | bit(.keyUp)
        }
        let ready = DispatchSemaphore(value: 0)
        var created = false
        let t = Thread { [self] in
            if let port = CGEvent.tapCreate(
                tap: .cgSessionEventTap, place: .headInsertEventTap, options: .listenOnly,
                eventsOfInterest: mask, callback: inputTapCallback,
                userInfo: Unmanaged.passUnretained(self).toOpaque())
            {
                let rl = CFRunLoopGetCurrent()
                let src = CFMachPortCreateRunLoopSource(kCFAllocatorDefault, port, 0)
                CFRunLoopAddSource(rl, src, .commonModes)
                CGEvent.tapEnable(tap: port, enable: true)
                self.tap = port
                self.runLoop = rl
                created = true
                ready.signal()
                CFRunLoopRun()
                CFMachPortInvalidate(port)
                self.tap = nil
                self.runLoop = nil
                self.threadDone.signal()
            } else {
                ready.signal()
            }
        }
        t.name = "rec.input"
        t.qualityOfService = .utility
        t.start()
        ready.wait()
        if !created {
            startFallbackTimer()
        }
    }

    func handleTapEvent(type: CGEventType, event: CGEvent) {
        if type == .tapDisabledByTimeout || type == .tapDisabledByUserInput {
            if let tap { CGEvent.tapEnable(tap: tap, enable: true) }
            return
        }
        let ps = pauseState()
        if ps.paused { return }
        let t = now() - ps.offset
        switch type {
        case .mouseMoved, .leftMouseDragged, .rightMouseDragged, .otherMouseDragged:
            let loc = event.location
            lock.lock()
            // Coalesce high-polling-rate mice (e.g. 1000 Hz) to <= 125 Hz.
            if loc != lastLoc && (t - lastMoveTime) >= 0.008 {
                lastLoc = loc
                lastMoveTime = t
                events.append(.init(
                    t: t, x: Double(loc.x - origin.x), y: Double(loc.y - origin.y), k: .move, b: 0))
            }
            lock.unlock()
        case .leftMouseDown, .leftMouseUp, .rightMouseDown, .rightMouseUp:
            let loc = event.location
            let kind: CursorLog.Pointer.Kind = (type == .leftMouseDown || type == .rightMouseDown) ? .down : .up
            let btn = (type == .rightMouseDown || type == .rightMouseUp) ? 1 : 0
            lock.lock()
            lastLoc = loc
            events.append(.init(
                t: t, x: Double(loc.x - origin.x), y: Double(loc.y - origin.y), k: kind, b: btn))
            lock.unlock()
        case .keyDown:
            if event.getIntegerValueField(.keyboardEventAutorepeat) != 0 { return }
            let code = UInt16(event.getIntegerValueField(.keyboardEventKeycode))
            if modifierKeyCodes.contains(code) { return }
            let secure = IsSecureEventInputEnabled()
            let flags = event.flags
            var mods: [String] = []
            if flags.contains(.maskControl) { mods.append("ctrl") }
            if flags.contains(.maskAlternate) { mods.append("alt") }
            if flags.contains(.maskShift) { mods.append("shift") }
            if flags.contains(.maskCommand) { mods.append("cmd") }
            lock.lock()
            keysDown.insert(code)
            if !secure, let label = keyLabels[code] {
                keyEvents.append(.init(t: t, k: .down, code: code, key: label, mods: mods))
            }
            lock.unlock()
        case .keyUp:
            let code = UInt16(event.getIntegerValueField(.keyboardEventKeycode))
            if modifierKeyCodes.contains(code) { return }
            lock.lock()
            if keysDown.remove(code) != nil {
                keyEvents.append(.init(t: t, k: .up, code: code, key: nil, mods: nil))
            }
            lock.unlock()
        default:
            break
        }
    }

    private func startFallbackTimer() {
        let q = DispatchQueue(label: "rec.input.fallback", qos: .utility)
        let t = DispatchSource.makeTimerSource(queue: q)
        t.schedule(deadline: .now(), repeating: .milliseconds(16), leeway: .milliseconds(2))
        t.setEventHandler { [weak self] in self?.pollFallback() }
        t.resume()
        fallbackQueue = q
        fallbackTimer = t
    }

    private func pollFallback() {
        let ps = pauseState()
        if ps.paused { return }
        guard let loc = CGEvent(source: nil)?.location else { return }
        let x = Double(loc.x - origin.x)
        let y = Double(loc.y - origin.y)
        let t = now() - ps.offset
        let left = CGEventSource.buttonState(.combinedSessionState, button: .left)
        let right = CGEventSource.buttonState(.combinedSessionState, button: .right)
        lock.lock()
        if left != lastLeft { events.append(.init(t: t, x: x, y: y, k: left ? .down : .up, b: 0)); lastLeft = left }
        if right != lastRight { events.append(.init(t: t, x: x, y: y, k: right ? .down : .up, b: 1)); lastRight = right }
        if loc != lastLoc {
            events.append(.init(t: t, x: x, y: y, k: .move, b: 0))
            lastLoc = loc
        }
        lock.unlock()
        if wantKeys && keysGranted { pollKeysFallback(t) }
    }

    private func pollKeysFallback(_ t: Double) {
        let secure = IsSecureEventInputEnabled()
        let flags = CGEventSource.flagsState(.combinedSessionState)
        var mods: [String] = []
        if flags.contains(.maskControl) { mods.append("ctrl") }
        if flags.contains(.maskAlternate) { mods.append("alt") }
        if flags.contains(.maskShift) { mods.append("shift") }
        if flags.contains(.maskCommand) { mods.append("cmd") }
        lock.lock()
        defer { lock.unlock() }
        for code in UInt16(0)..<UInt16(128) where !modifierKeyCodes.contains(code) {
            let down = CGEventSource.keyState(.combinedSessionState, key: CGKeyCode(code))
            if down == keysDown.contains(code) { continue }
            if down {
                keysDown.insert(code)
                guard !secure, let label = keyLabels[code] else { continue }
                keyEvents.append(.init(t: t, k: .down, code: code, key: label, mods: mods))
            } else {
                keysDown.remove(code)
                keyEvents.append(.init(t: t, k: .up, code: code, key: nil, mods: nil))
            }
        }
    }

    func stop() -> ([CursorLog.Pointer], [CursorLog.Key]) {
        if let port = tap {
            CGEvent.tapEnable(tap: port, enable: false)
        }
        if let rl = runLoop {
            CFRunLoopStop(rl)
            _ = threadDone.wait(timeout: .now() + 0.5)
        }
        if let timer = fallbackTimer {
            timer.cancel()
            fallbackTimer = nil
            fallbackQueue?.sync {}
        }
        lock.lock()
        defer { lock.unlock() }
        return (events, keyEvents)
    }
}

final class Recorder: NSObject, SCStreamOutput, SCStreamDelegate, AVCaptureVideoDataOutputSampleBufferDelegate,
    AVCaptureAudioDataOutputSampleBufferDelegate
{
    let dir: URL
    let target: Target
    let fps: Int
    var stream: SCStream?
    /// Audio-only stream, when the target records audio through its own filter.
    var audioStream: SCStream?
    var writer: AVAssetWriter!
    var vIn: AVAssetWriterInput!
    var sysIn: AVAssetWriterInput?
    var micIn: AVAssetWriterInput?
    var started = false
    var t0: Double = 0  // host-time seconds of first screen frame
    var lastPTS = CMTime.zero
    /// Dedicated queues so 60 Hz screen capture and camera capture never serialize behind each other.
    let screenQueue = DispatchQueue(label: "rec.screen", qos: .userInitiated)
    let camQueue = DispatchQueue(label: "rec.camera", qos: .userInitiated)

    // pause: samples are dropped while paused; later samples shift back by the paused time.
    let stateLock = NSLock()
    var paused = false
    var pauseStart: Double = 0
    var offset: Double = 0

    // camera (all mutated exclusively on camQueue after startCamera)
    var camSession: AVCaptureSession?
    var camWriter: AVAssetWriter?
    var camIn: AVAssetWriterInput?
    var camAdaptor: AVAssetWriterInputPixelBufferAdaptor?
    var camWidth = 0
    var camHeight = 0
    var camStarted = false
    var camFailed = false
    var camFramesWritten = 0
    var camT0: Double = 0
    var camLastPTS = CMTime.invalid
    var camFitCI: CIContext?
    var previewPump: CameraPreviewPump?

    // cursor & keys
    var inputMonitor: InputMonitor?
    var wantSystem: Bool
    var wantMic: Bool { micId != nil }
    let wantKeys: Bool
    var keysGranted = false
    var keyLabels: [UInt16: String] = [:]
    /// AVCaptureDevice.uniqueID of the microphone to record, if any.
    let micId: String?

    init(dir: URL, target: Target, fps: Int, system: Bool, micId: String?, keys: Bool) {
        self.dir = dir
        self.target = target
        self.fps = fps
        self.wantSystem = system
        self.micId = micId
        self.wantKeys = keys
    }

    func pauseState() -> (paused: Bool, offset: Double) {
        stateLock.lock()
        let r = (paused, offset)
        stateLock.unlock()
        return r
    }

    func start(cameraId: String?, previewSocket: String?, previewSize: Int) async throws {
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        let url = dir.appendingPathComponent("screen.mp4")
        try? FileManager.default.removeItem(at: url)
        writer = try AVAssetWriter(outputURL: url, fileType: .mp4)
        let w = target.width & ~1
        let h = target.height & ~1
        let settings: [String: Any] = [
            AVVideoCodecKey: AVVideoCodecType.hevc,
            AVVideoWidthKey: w, AVVideoHeightKey: h,
            AVVideoColorPropertiesKey: [
                AVVideoColorPrimariesKey: AVVideoColorPrimaries_ITU_R_709_2,
                AVVideoTransferFunctionKey: AVVideoTransferFunction_ITU_R_709_2,
                AVVideoYCbCrMatrixKey: AVVideoYCbCrMatrix_ITU_R_709_2,
            ],
            AVVideoCompressionPropertiesKey: [
                AVVideoAverageBitRateKey: min(30_000_000, max(6_000_000, w * h * 2)),
                AVVideoExpectedSourceFrameRateKey: fps,
                AVVideoMaxKeyFrameIntervalKey: fps * 2,
                AVVideoAllowFrameReorderingKey: false,
                kVTCompressionPropertyKey_RealTime as String: true,
            ],
        ]
        vIn = AVAssetWriterInput(mediaType: .video, outputSettings: settings)
        vIn.expectsMediaDataInRealTime = true
        writer.add(vIn)
        let aset: [String: Any] = [
            AVFormatIDKey: kAudioFormatMPEG4AAC, AVNumberOfChannelsKey: 2, AVSampleRateKey: 48000,
            AVEncoderBitRateKey: 160_000,
        ]
        if wantSystem {
            sysIn = AVAssetWriterInput(mediaType: .audio, outputSettings: aset)
            sysIn!.expectsMediaDataInRealTime = true
            writer.add(sysIn!)
        }
        if wantMic {
            micIn = AVAssetWriterInput(mediaType: .audio, outputSettings: aset)
            micIn!.expectsMediaDataInRealTime = true
            writer.add(micIn!)
        }
        guard writer.startWriting() else {
            throw HelperError(
                message: "Could not start writing screen.mp4: \(writer.error?.localizedDescription ?? "unknown error").")
        }

        let cfg = streamConfig(target, fps: fps, forRecording: true)
        // Audio rides on the video stream unless the target gives it its own filter. The
        // audio stream still has to produce (tiny, slow) video frames; they go unhandled.
        let split = target.audioFilter != nil && (wantSystem || wantMic)
        let acfg: SCStreamConfiguration
        if split {
            acfg = SCStreamConfiguration()
            acfg.width = 2
            acfg.height = 2
            acfg.pixelFormat = kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange
            acfg.queueDepth = 1
            acfg.minimumFrameInterval = CMTime(value: 1, timescale: 1)
        } else {
            acfg = cfg
        }
        if wantSystem {
            acfg.capturesAudio = true
            acfg.sampleRate = 48000
            acfg.channelCount = 2
        }
        if wantMic, #available(macOS 15.0, *) {
            acfg.captureMicrophone = true
            // Without this ScreenCaptureKit records the system default input, not the mic the
            // user picked in the capture bar.
            if let id = micId { acfg.microphoneCaptureDeviceID = id }
        }
        let s = SCStream(filter: target.filter, configuration: cfg, delegate: self)
        try s.addStreamOutput(self, type: .screen, sampleHandlerQueue: screenQueue)
        var a = s
        if split, let af = target.audioFilter {
            a = SCStream(filter: af, configuration: acfg, delegate: self)
            audioStream = a
        }
        if wantSystem { try a.addStreamOutput(self, type: .audio, sampleHandlerQueue: screenQueue) }
        if wantMic, #available(macOS 15.0, *) {
            try a.addStreamOutput(self, type: .microphone, sampleHandlerQueue: screenQueue)
        }
        stream = s
        if let cid = cameraId {
            try startCamera(cid, previewSocket: previewSocket, previewSize: previewSize)
        }
        if wantKeys {
            // Reading key state needs Input Monitoring; ask once, and say in the file if refused.
            keysGranted = CGPreflightListenEventAccess() || CGRequestListenEventAccess()
            keyLabels = keyboardLabels()
        }
        let monitor = InputMonitor(
            origin: target.origin, wantKeys: wantKeys, keysGranted: keysGranted,
            keyLabels: keyLabels, pauseState: { [weak self] in self?.pauseState() ?? (true, 0) })
        monitor.start()
        inputMonitor = monitor
        try await s.startCapture()
        try await audioStream?.startCapture()
        emit([
            "event": "started", "width": target.width, "height": target.height,
            "excluded_apps": target.excludedApps,
        ])
    }

    func startCamera(_ id: String, previewSocket: String?, previewSize: Int) throws {
        guard let dev = AVCaptureDevice(uniqueID: id) ?? cameraDevices().first(where: { $0.uniqueID == id }) else {
            fail("Camera '\(id)' not found.")
        }
        if let sock = previewSocket, let fd = connectUnixSocket(sock) {
            previewPump = CameraPreviewPump(fd: fd, ownsFd: true, side: previewSize, maxFps: 20)
        }
        let session = AVCaptureSession()
        session.beginConfiguration()
        // 720p is sharper than the editor's 640px preview and 960px export cap while cutting
        // Continuity Camera Wi-Fi/USB bandwidth and decode load by up to 9x vs 4K .high.
        if session.canSetSessionPreset(.hd1280x720) {
            session.sessionPreset = .hd1280x720
        } else if session.canSetSessionPreset(.high) {
            session.sessionPreset = .high
        }
        let input = try AVCaptureDeviceInput(device: dev)
        guard session.canAddInput(input) else { fail("Cannot use camera '\(dev.localizedName)'.") }
        session.addInput(input)
        let out = AVCaptureVideoDataOutput()
        out.alwaysDiscardsLateVideoFrames = true
        // Native NV12 (420v): avoids YUV->BGRA->YUV double conversion on every camera frame.
        out.videoSettings = [
            kCVPixelBufferPixelFormatTypeKey as String: kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange
        ]
        out.setSampleBufferDelegate(self, queue: camQueue)
        guard session.canAddOutput(out) else { fail("Cannot read frames from '\(dev.localizedName)'.") }
        session.addOutput(out)
        session.commitConfiguration()
        // Cap camera capture to 30 fps when the device supports it.
        if dev.activeFormat.videoSupportedFrameRateRanges.contains(where: {
            $0.minFrameRate <= 30 && $0.maxFrameRate >= 30
        }) {
            do {
                try dev.lockForConfiguration()
                let dur = CMTime(value: 1, timescale: 30)
                dev.activeVideoMinFrameDuration = dur
                dev.activeVideoMaxFrameDuration = dur
                dev.unlockForConfiguration()
            } catch {}
        }
        camSession = session
        session.startRunning()
    }

    /// Lazily open camera.mp4 on the first actual frame so Continuity Camera / external webcams
    /// always get an AVAssetWriter matching the exact negotiated frame dimensions. Runs on `camQueue`.
    func openCameraWriter(_ pb: CVPixelBuffer, at pts: CMTime) {
        let cw = CVPixelBufferGetWidth(pb) & ~1
        let ch = CVPixelBufferGetHeight(pb) & ~1
        guard cw >= 2, ch >= 2 else { return }
        let url = dir.appendingPathComponent("camera.mp4")
        try? FileManager.default.removeItem(at: url)
        do {
            let w = try AVAssetWriter(outputURL: url, fileType: .mp4)
            let inp = AVAssetWriterInput(
                mediaType: .video,
                outputSettings: [
                    AVVideoCodecKey: AVVideoCodecType.h264,
                    AVVideoWidthKey: cw,
                    AVVideoHeightKey: ch,
                    AVVideoColorPropertiesKey: [
                        AVVideoColorPrimariesKey: AVVideoColorPrimaries_ITU_R_709_2,
                        AVVideoTransferFunctionKey: AVVideoTransferFunction_ITU_R_709_2,
                        AVVideoYCbCrMatrixKey: AVVideoYCbCrMatrix_ITU_R_709_2,
                    ],
                    AVVideoCompressionPropertiesKey: [
                        AVVideoAverageBitRateKey: 4_500_000,
                        AVVideoExpectedSourceFrameRateKey: 30,
                        AVVideoMaxKeyFrameIntervalKey: 60,
                        AVVideoAllowFrameReorderingKey: false,
                        kVTCompressionPropertyKey_RealTime as String: true,
                    ],
                ])
            inp.expectsMediaDataInRealTime = true
            w.add(inp)
            let adaptor = AVAssetWriterInputPixelBufferAdaptor(
                assetWriterInput: inp,
                sourcePixelBufferAttributes: [
                    kCVPixelBufferPixelFormatTypeKey as String: kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange,
                    kCVPixelBufferWidthKey as String: cw,
                    kCVPixelBufferHeightKey as String: ch,
                ])
            guard w.startWriting() else {
                camFailed = true
                emit(["event": "warning", "message": "Camera writer failed to start: \(w.error?.localizedDescription ?? "unknown error")"])
                return
            }
            w.startSession(atSourceTime: pts)
            camWidth = cw
            camHeight = ch
            camWriter = w
            camIn = inp
            camAdaptor = adaptor
            camStarted = true
            camT0 = pts.seconds
        } catch {
            camFailed = true
            emit(["event": "warning", "message": "Could not create camera.mp4: \(error.localizedDescription)"])
        }
    }

    /// Fit a rotated or resized camera frame into the writer's dimensions. Runs on `camQueue`.
    func fittedCamera(_ pb: CVPixelBuffer) -> CVPixelBuffer? {
        if CVPixelBufferGetWidth(pb) & ~1 == camWidth, CVPixelBufferGetHeight(pb) & ~1 == camHeight {
            return pb
        }
        guard let pool = camAdaptor?.pixelBufferPool else { return nil }
        var made: CVPixelBuffer?
        CVPixelBufferPoolCreatePixelBuffer(nil, pool, &made)
        guard let out = made else { return nil }
        if camFitCI == nil {
            camFitCI = CIContext(options: [.cacheIntermediates: false])
        }
        guard let ci = camFitCI else { return nil }
        let src = CIImage(cvPixelBuffer: pb)
        let k = min(CGFloat(camWidth) / src.extent.width, CGFloat(camHeight) / src.extent.height)
        let placed = src.transformed(by: CGAffineTransform(scaleX: k, y: k)).transformed(
            by: CGAffineTransform(
                translationX: (CGFloat(camWidth) - src.extent.width * k) / 2,
                y: (CGFloat(camHeight) - src.extent.height * k) / 2))
        let bounds = CGRect(x: 0, y: 0, width: camWidth, height: camHeight)
        ci.render(
            placed.composited(over: CIImage(color: .black).cropped(to: bounds)), to: out, bounds: bounds,
            colorSpace: nil)
        return out
    }

    // SCStreamOutput (runs on screenQueue)
    func stream(_ stream: SCStream, didOutputSampleBuffer sb: CMSampleBuffer, of type: SCStreamOutputType) {
        autoreleasepool {
            guard sb.isValid else { return }
            let ps = pauseState()
            switch type {
            case .screen:
                guard let attachments = CMSampleBufferGetSampleAttachmentsArray(sb, createIfNecessary: false)
                    as? [[SCStreamFrameInfo: Any]],
                    let raw = attachments.first?[.status] as? Int, SCFrameStatus(rawValue: raw) == .complete
                else { return }
                if ps.paused { return }
                if target.masksSharingPill, let pb = CMSampleBufferGetImageBuffer(sb) {
                    maskSharingPill(pb, pointsWide: target.sizePoints.width)
                }
                guard let sb = retimed(sb, offset: ps.offset) else { return }
                let pts = CMSampleBufferGetPresentationTimeStamp(sb)
                if !started {
                    started = true
                    t0 = pts.seconds
                    writer.startSession(atSourceTime: pts)
                }
                if vIn.isReadyForMoreMediaData {
                    if vIn.append(sb) { lastPTS = pts }
                }
            case .audio:
                if ps.paused { return }
                if started, let i = sysIn, i.isReadyForMoreMediaData, let sb = retimed(sb, offset: ps.offset),
                    CMSampleBufferGetPresentationTimeStamp(sb).seconds >= t0
                { i.append(sb) }
            default:
                if #available(macOS 15.0, *), type == .microphone {
                    if ps.paused { return }
                    if started, let i = micIn, i.isReadyForMoreMediaData, let sb = retimed(sb, offset: ps.offset),
                        CMSampleBufferGetPresentationTimeStamp(sb).seconds >= t0
                    { i.append(sb) }
                }
            }
        }
    }

    func stream(_ stream: SCStream, didStopWithError error: Error) {
        emit(["event": "warning", "message": "Capture stream stopped: \(error.localizedDescription)"])
    }

    // AVCapture camera frames (runs on camQueue)
    func captureOutput(_ output: AVCaptureOutput, didOutput sb: CMSampleBuffer, from c: AVCaptureConnection) {
        autoreleasepool {
            guard sb.isValid, let pb = CMSampleBufferGetImageBuffer(sb) else { return }
            previewPump?.submit(pb)
            let ps = pauseState()
            if ps.paused || camFailed { return }
            guard let session = camSession else { return }
            // Convert from the camera's capture clock (especially Continuity Camera) onto the
            // host clock so camera_offset matches SCStream's t0 accurately.
            let hostPts = hostTime(sb, session)
            let pts = ps.offset == 0
                ? hostPts
                : CMTimeSubtract(hostPts, CMTime(seconds: ps.offset, preferredTimescale: 1_000_000_000))
            if camWriter == nil {
                openCameraWriter(pb, at: pts)
            }
            guard let w = camWriter, let i = camIn, let adaptor = camAdaptor, w.status == .writing else { return }
            if camLastPTS.isValid, pts <= camLastPTS { return }
            guard i.isReadyForMoreMediaData, let frame = fittedCamera(pb) else { return }
            if adaptor.append(frame, withPresentationTime: pts) {
                camLastPTS = pts
                camFramesWritten += 1
            } else if w.status == .failed {
                camFailed = true
                emit(["event": "warning", "message": "Camera recording stopped: \(w.error?.localizedDescription ?? "writer failed")"])
            }
        }
    }

    /// Shift a sample back by the total paused time so the file has no gap.
    func retimed(_ sb: CMSampleBuffer, offset: Double) -> CMSampleBuffer? {
        if offset == 0 { return sb }
        var count: CMItemCount = 0
        CMSampleBufferGetSampleTimingInfoArray(sb, entryCount: 0, arrayToFill: nil, entriesNeededOut: &count)
        if count == 0 { return sb }
        var info = [CMSampleTimingInfo](repeating: CMSampleTimingInfo(), count: count)
        CMSampleBufferGetSampleTimingInfoArray(sb, entryCount: count, arrayToFill: &info, entriesNeededOut: &count)
        let d = CMTime(seconds: offset, preferredTimescale: 1_000_000_000)
        for k in 0..<count {
            info[k].presentationTimeStamp = CMTimeSubtract(info[k].presentationTimeStamp, d)
            if info[k].decodeTimeStamp.isValid {
                info[k].decodeTimeStamp = CMTimeSubtract(info[k].decodeTimeStamp, d)
            }
        }
        var out: CMSampleBuffer?
        CMSampleBufferCreateCopyWithNewTiming(
            allocator: nil, sampleBuffer: sb, sampleTimingEntryCount: count, sampleTimingArray: &info,
            sampleBufferOut: &out)
        return out
    }

    func pause() {
        stateLock.lock()
        if !paused {
            paused = true
            pauseStart = now()
        }
        stateLock.unlock()
    }

    func resume() {
        stateLock.lock()
        if paused {
            offset += now() - pauseStart
            paused = false
        }
        stateLock.unlock()
    }

    func stop() async {
        let (rawEvents, rawKeys) = inputMonitor?.stop() ?? ([], [])
        inputMonitor = nil
        try? await stream?.stopCapture()
        try? await audioStream?.stopCapture()
        camSession?.stopRunning()
        previewPump?.close()
        previewPump = nil

        await withCheckedContinuation { (cont: CheckedContinuation<Void, Never>) in
            screenQueue.async {
                self.vIn.markAsFinished()
                self.sysIn?.markAsFinished()
                self.micIn?.markAsFinished()
                if self.started { self.writer.endSession(atSourceTime: self.lastPTS) }
                self.writer.finishWriting { cont.resume() }
            }
        }
        await withCheckedContinuation { (cont: CheckedContinuation<Void, Never>) in
            camQueue.async {
                guard let cw = self.camWriter, cw.status == .writing else {
                    cont.resume()
                    return
                }
                self.camIn?.markAsFinished()
                if self.camLastPTS.isValid { cw.endSession(atSourceTime: self.camLastPTS) }
                cw.finishWriting { cont.resume() }
            }
        }

        let hasCamera = camFramesWritten > 0 && camWriter?.status == .completed
        if !hasCamera {
            try? FileManager.default.removeItem(at: dir.appendingPathComponent("camera.mp4"))
        }

        // Rebase to screen t0. Event timestamps and SCStream PTS share the host clock.
        var events = rawEvents
        var keyEvents = rawKeys
        for i in events.indices { events[i].t = max(0, events[i].t - t0) }
        for i in keyEvents.indices { keyEvents[i].t = max(0, keyEvents[i].t - t0) }
        let meta = CursorLog.Meta(
            width: target.width, height: target.height, scale: target.scale,
            fps: fps, points_w: target.sizePoints.width, points_h: target.sizePoints.height,
            camera_offset: hasCamera ? camT0 - t0 : 0, has_camera: hasCamera,
            has_system_audio: wantSystem, has_mic: wantMic)
        let log = CursorLog(
            meta: meta, events: events, keys: wantKeys ? keyEvents : nil,
            keys_access: wantKeys ? keysGranted : nil)
        do {
            let data = try JSONEncoder().encode(log)
            try data.write(to: dir.appendingPathComponent("cursor.json"), options: .atomic)
        } catch {
            emit(["event": "warning", "message": "The video was saved without its cursor track. \(error.localizedDescription)"])
        }
        emit(["event": "stopped", "dir": dir.path, "events": events.count])
    }
}

/// Shift, Control, Option, Command, Caps Lock and Fn: these modify a press rather than being one.
let modifierKeyCodes: Set<UInt16> = [54, 55, 56, 57, 58, 59, 60, 61, 62, 63]

/// Keys whose cap shows a symbol or word rather than the character they type.
let specialKeyLabels: [UInt16: String] = [
    36: "return", 48: "tab", 49: "space", 51: "delete", 53: "esc", 117: "fwd-delete",
    76: "enter", 123: "left", 124: "right", 125: "down", 126: "up", 115: "home", 119: "end",
    116: "pageup", 121: "pagedown", 122: "F1", 120: "F2", 99: "F3", 118: "F4", 96: "F5",
    97: "F6", 98: "F7", 100: "F8", 101: "F9", 109: "F10", 103: "F11", 111: "F12",
]

/// What each key code types on the current keyboard layout with no modifiers held, so a
/// German or French layout shows its own letters. Special keys get names the app draws as
/// symbols.
func keyboardLabels() -> [UInt16: String] {
    func build() -> [UInt16: String] {
        var out = specialKeyLabels
        guard let src = TISCopyCurrentKeyboardLayoutInputSource()?.takeRetainedValue(),
            let raw = TISGetInputSourceProperty(src, kTISPropertyUnicodeKeyLayoutData)
        else { return out }
        let data = Unmanaged<CFData>.fromOpaque(raw).takeUnretainedValue() as Data
        data.withUnsafeBytes { (buf: UnsafeRawBufferPointer) in
            guard let layout = buf.baseAddress?.assumingMemoryBound(to: UCKeyboardLayout.self) else { return }
            for code in UInt16(0)..<UInt16(128) where out[code] == nil && !modifierKeyCodes.contains(code) {
                var dead: UInt32 = 0
                var chars = [UniChar](repeating: 0, count: 4)
                var len = 0
                let err = UCKeyTranslate(
                    layout, code, UInt16(kUCKeyActionDisplay), 0, UInt32(LMGetKbdType()),
                    OptionBits(kUCKeyTranslateNoDeadKeysBit), &dead, chars.count, &len, &chars)
                guard err == noErr, len > 0 else { continue }
                let s = String(utf16CodeUnits: chars, count: len)
                if !s.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty,
                    s.unicodeScalars.allSatisfy({ !CharacterSet.controlCharacters.contains($0) })
                {
                    out[code] = s
                }
            }
        }
        return out
    }
    // Text Input Sources must be read on the main thread.
    if Thread.isMainThread { return build() }
    return DispatchQueue.main.sync { build() }
}

func runRecord() async {
    guard let spec = arg("--target"), let out = arg("--out") else { fail("record needs --target and --out") }
    if spec.hasPrefix("phone:") { return await runPhoneRecord(String(spec.dropFirst(6)), out: out) }
    let t = await resolveTarget(spec, excludeParent: true)
    let rec = Recorder(
        dir: URL(fileURLWithPath: out), target: t, fps: Int(arg("--fps") ?? "60") ?? 60,
        system: flag("--system-audio"), micId: arg("--mic"), keys: flag("--keys"))
    let previewSize = max(64, min(1024, Int(arg("--camera-preview-size") ?? "320") ?? 320))
    do {
        try await rec.start(
            cameraId: arg("--camera"), previewSocket: arg("--camera-preview"),
            previewSize: previewSize)
    } catch {
        fail("Could not start recording: \(error.localizedDescription)")
    }
    await awaitStop(pause: rec.pause, resume: rec.resume)
    await rec.stop()
}

// MARK: - person segmentation

func runSegment() async {
    guard let inPath = arg("--in"), let outPath = arg("--out") else { fail("segment needs --in and --out") }
    let asset = AVURLAsset(url: URL(fileURLWithPath: inPath))
    guard let track = try? await asset.loadTracks(withMediaType: .video).first else { fail("No video track in \(inPath)") }
    guard let reader = try? AVAssetReader(asset: asset) else { fail("Cannot read \(inPath)") }
    let out = AVAssetReaderTrackOutput(
        track: track, outputSettings: [kCVPixelBufferPixelFormatTypeKey as String: kCVPixelFormatType_32BGRA])
    reader.add(out)
    guard reader.startReading() else { fail(reader.error?.localizedDescription ?? "Cannot decode the camera video.") }
    let fps = (try? await track.load(.nominalFrameRate)) ?? 30
    let size = (try? await track.load(.naturalSize)) ?? CGSize(width: 1280, height: 720)
    guard size.width > 0, size.height > 0 else { fail("The camera video has no frame dimensions.") }
    let mw = 256
    let mh = max(2, Int((Double(mw) * Double(size.height) / Double(size.width)).rounded()))
    // Reserve the header, then stream masks into a sibling file. The app can
    // remove the staging file even when it has to stop this helper mid-frame.
    let staging = flag("--temporary") ? outPath : "\(outPath).\(UUID().uuidString).partial"
    let url = URL(fileURLWithPath: staging)
    do { try Data(count: 16).write(to: url, options: .withoutOverwriting) }
    catch { fail("Cannot create camera mask: \(error.localizedDescription)") }
    var count = 0
    let req = VNGeneratePersonSegmentationRequest()
    req.qualityLevel = .balanced
    req.outputPixelFormat = kCVPixelFormatType_OneComponent8
    let ctx = CIContext()
    let gray = CGColorSpaceCreateDeviceGray()
    let empty = Data(count: mw * mh)
    var frame = Data(count: mw * mh)
    do {
        let file = try FileHandle(forWritingTo: url)
        try file.seek(toOffset: 16)
        while let sb = out.copyNextSampleBuffer() {
            guard let pb = CMSampleBufferGetImageBuffer(sb) else { continue }
            try autoreleasepool {
                let handler = VNImageRequestHandler(cvPixelBuffer: pb, options: [:])
                guard (try? handler.perform([req])) != nil, let mask = req.results?.first?.pixelBuffer else {
                    try file.write(contentsOf: empty)
                    return
                }
                var ci = CIImage(cvPixelBuffer: mask)
                ci = ci.transformed(by: CGAffineTransform(
                    scaleX: CGFloat(mw) / ci.extent.width, y: CGFloat(mh) / ci.extent.height))
                frame.withUnsafeMutableBytes { bytes in
                    guard let base = bytes.baseAddress else { return }
                    ctx.render(
                        ci, toBitmap: base, rowBytes: mw, bounds: CGRect(x: 0, y: 0, width: mw, height: mh),
                        format: .L8, colorSpace: gray)
                }
                try file.write(contentsOf: frame)
            }
            count += 1
            if count % 15 == 0 { emit(["event": "progress", "frames": count]) }
        }
        guard reader.status == .completed, count > 0 else {
            throw reader.error ?? CocoaError(.fileReadCorruptFile)
        }
        var header = Data()
        for v in [UInt32(mw), UInt32(mh), UInt32(count), UInt32(max(1, fps.rounded()))] {
            var le = v.littleEndian
            header.append(Data(bytes: &le, count: 4))
        }
        try file.seek(toOffset: 0)
        try file.write(contentsOf: header)
        try file.close()
        if staging != outPath && rename(staging, outPath) != 0 {
            throw POSIXError(POSIXErrorCode(rawValue: errno) ?? .EIO)
        }
    } catch {
        try? FileManager.default.removeItem(at: url)
        fail("Camera mask was not saved: \(error.localizedDescription)")
    }
    emit(["event": "segmented", "path": outPath, "frames": count, "width": mw, "height": mh])
}

// MARK: - camera still

func runCameraStill() async {
    guard let id = arg("--camera"), let out = arg("--out") else { fail("camera-preview needs --camera and --out") }
    guard let dev = AVCaptureDevice(uniqueID: id) else { fail("Camera '\(id)' not found.") }
    let session = AVCaptureSession()
    guard let input = try? AVCaptureDeviceInput(device: dev), session.canAddInput(input) else { fail("Cannot open camera.") }
    session.addInput(input)
    let output = AVCaptureVideoDataOutput()
    output.videoSettings = [kCVPixelBufferPixelFormatTypeKey as String: kCVPixelFormatType_32BGRA]
    final class Grab: NSObject, AVCaptureVideoDataOutputSampleBufferDelegate {
        var done = false
        let out: String
        init(_ o: String) { out = o }
        func captureOutput(_ o: AVCaptureOutput, didOutput sb: CMSampleBuffer, from c: AVCaptureConnection) {
            guard !done, let pb = CMSampleBufferGetImageBuffer(sb) else { return }
            done = true
            let ci = CIImage(cvPixelBuffer: pb)
            let rep = NSBitmapImageRep(ciImage: ci)
            if let d = rep.representation(using: .png, properties: [:]) {
                try? d.write(to: URL(fileURLWithPath: out))
                emit(["event": "camera-still", "path": out])
            }
            exit(0)
        }
    }
    let grab = Grab(out)
    output.setSampleBufferDelegate(grab, queue: DispatchQueue(label: "grab"))
    session.addOutput(output)
    session.startRunning()
    try? await Task.sleep(nanoseconds: 6_000_000_000)
    fail("Camera produced no frames within 6s.")
}

// MARK: - camera stream

func runCameraStream() async {
    guard let id = arg("--camera") else { fail("camera-stream needs --camera") }
    let side = max(64, min(1024, Int(arg("--size") ?? "320") ?? 320))
    guard let dev = AVCaptureDevice(uniqueID: id) ?? cameraDevices().first(where: { $0.uniqueID == id }) else {
        fail("Camera '\(id)' not found.")
    }
    let session = AVCaptureSession()
    session.beginConfiguration()
    // Preview bubble is 200pt; VGA/medium avoids pulling 4K over Continuity Camera just to downscale.
    if session.canSetSessionPreset(.vga640x480) {
        session.sessionPreset = .vga640x480
    } else if session.canSetSessionPreset(.medium) {
        session.sessionPreset = .medium
    } else if session.canSetSessionPreset(.high) {
        session.sessionPreset = .high
    }
    guard let input = try? AVCaptureDeviceInput(device: dev), session.canAddInput(input) else {
        fail("Cannot open camera '\(dev.localizedName)'. Check Camera access in System Settings.")
    }
    session.addInput(input)
    let output = AVCaptureVideoDataOutput()
    output.alwaysDiscardsLateVideoFrames = true
    output.videoSettings = [
        kCVPixelBufferPixelFormatTypeKey as String: kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange
    ]
    final class Forwarder: NSObject, AVCaptureVideoDataOutputSampleBufferDelegate {
        let pump: CameraPreviewPump
        init(_ side: Int) {
            pump = CameraPreviewPump(fd: STDOUT_FILENO, ownsFd: false, side: side, maxFps: 24)
        }
        func captureOutput(_ o: AVCaptureOutput, didOutput sb: CMSampleBuffer, from c: AVCaptureConnection) {
            autoreleasepool {
                guard let pb = CMSampleBufferGetImageBuffer(sb) else { return }
                pump.submit(pb)
            }
        }
    }
    let forwarder = Forwarder(side)
    output.setSampleBufferDelegate(forwarder, queue: DispatchQueue(label: "camera.stream", qos: .utility))
    guard session.canAddOutput(output) else { fail("Cannot read frames from '\(dev.localizedName)'.") }
    session.addOutput(output)
    session.commitConfiguration()
    session.startRunning()
    // Run until the app closes our stdin (or goes away).
    await withCheckedContinuation { (c: CheckedContinuation<Void, Never>) in
        DispatchQueue.global().async {
            while readLine() != nil {}
            c.resume()
        }
    }
    session.stopRunning()
    forwarder.pump.close()
    _ = forwarder
}

// MARK: - web page snapshot

/// Renders a web page to PNG the way a person would see it once everything has loaded.
///
/// The page lives in a real, on-screen (but invisible and click-through) window: WebKit
/// throttles timers and animation frames for hidden or off-screen views, which leaves
/// scroll-reveal sections half-faded and hero animations blank. Readiness is judged by the
/// page itself (load event, web fonts, network quiet, images decoded), with a time budget so a
/// slow connection waits longer and a page that never goes quiet still gets captured.
///
/// Full-page captures keep the viewport at its real size and stitch viewport tiles. Growing the
/// view to the page height instead stretches every `100vh` block and fails past WebKit's
/// snapshot size limit.
@MainActor
final class WebShot: NSObject, WKNavigationDelegate {
    let web: WKWebView
    let window: NSWindow
    let out: String
    let width: CGFloat
    let viewport: CGFloat
    let full: Bool
    let hideChat: Bool
    let hideCookies: Bool
    var navigation: CheckedContinuation<Void, Error>?

    /// Tallest page we stitch, in points. Beyond this the PNG gets unwieldy (hundreds of MB).
    static let maxPageHeight: CGFloat = 15000

    init(url: URL, out: String, width: CGFloat, height: CGFloat, full: Bool, dark: Bool, hideChat: Bool, hideCookies: Bool) {
        self.out = out
        self.width = width
        self.viewport = height
        self.full = full
        self.hideChat = hideChat
        self.hideCookies = hideCookies
        let config = WKWebViewConfiguration()
        config.mediaTypesRequiringUserActionForPlayback = []
        // Keep every resource timing entry so "network quiet" can be measured on busy pages.
        config.userContentController.addUserScript(WKUserScript(
            source: "try { performance.setResourceTimingBufferSize(100000); } catch (e) {}",
            injectionTime: .atDocumentStart, forMainFrameOnly: true))
        if dark {
            let js = """
            (function(){
              try {
                var s = document.createElement('style');
                s.textContent = ':root { color-scheme: dark !important; }';
                (document.head || document.documentElement).appendChild(s);
              } catch (e) {}
              var orig = window.matchMedia.bind(window);
              window.matchMedia = function(q) {
                var query = String(q);
                if (query.indexOf('prefers-color-scheme') !== -1) {
                  return { matches: query.indexOf('dark') !== -1, media: query, onchange: null,
                    addListener: function(){}, removeListener: function(){},
                    addEventListener: function(){}, removeEventListener: function(){},
                    dispatchEvent: function(){ return false; } };
                }
                return orig(query);
              };
            })();
            """
            config.userContentController.addUserScript(
                WKUserScript(source: js, injectionTime: .atDocumentStart, forMainFrameOnly: true))
        }
        web = WKWebView(frame: NSRect(x: 0, y: 0, width: width, height: height), configuration: config)
        // On screen so WebKit treats the page as visible, but imperceptible, click-through and
        // kept out of screen captures.
        let screen = NSScreen.main?.frame ?? NSRect(x: 0, y: 0, width: width, height: height)
        window = NSWindow(
            contentRect: NSRect(x: screen.minX, y: screen.maxY - height, width: width, height: height),
            styleMask: [.borderless], backing: .buffered, defer: false)
        super.init()
        window.alphaValue = 0.01
        window.ignoresMouseEvents = true
        window.level = .floating
        window.sharingType = .none
        window.hasShadow = false
        window.collectionBehavior = [.canJoinAllSpaces, .ignoresCycle, .stationary]
        if dark {
            let appearance = NSAppearance(named: .darkAqua)
            window.appearance = appearance
            web.appearance = appearance
        }
        // WebKit marks a page hidden (no animation frames, throttled timers) unless it believes
        // the window is visible. Turn its occlusion check off when the SPI exists.
        let occlusion = NSSelectorFromString("_setWindowOcclusionDetectionEnabled:")
        if web.responds(to: occlusion) {
            web.perform(occlusion, with: false)
        }
        window.contentView = web
        window.orderFrontRegardless()
        web.navigationDelegate = self
        web.load(URLRequest(url: url))
    }

    // MARK: page scripts

    /// Waits for the load event, web fonts, a quiet network and decoded images, or the budget.
    static let settleJS = """
    const deadline = Date.now() + budget;
    const left = () => Math.max(0, deadline - Date.now());
    const sleep = ms => new Promise(r => setTimeout(r, ms));
    // Bounded: a throttled page may never deliver a frame.
    const frame = () => Promise.race([new Promise(r => requestAnimationFrame(() => r())), sleep(100)]);
    const t0 = Date.now(); const marks = [];
    const mark = n => marks.push(n + ':' + (Date.now() - t0));
    while (document.readyState !== 'complete' && left() > 0) await sleep(100);
    mark('ready');
    try { await Promise.race([document.fonts.ready, sleep(Math.min(5000, left()))]); } catch (e) {}
    // Only what draws the page counts; analytics beacons and polling never go quiet.
    const assets = new Set(['img', 'image', 'css', 'script', 'link', 'video', 'audio', 'font', 'iframe', 'other']);
    const loaded = () => performance.getEntriesByType('resource').filter(e => assets.has(e.initiatorType)).length;
    let count = loaded();
    let quietSince = Date.now();
    while (left() > 0) {
      await sleep(150);
      const n = loaded();
      if (n !== count) { count = n; quietSince = Date.now(); }
      else if (Date.now() - quietSince >= quiet) break;
    }
    mark('quiet');
    // Only images that are drawn near the viewport. Hidden carousel slides, lazy images far
    // below and unused responsive variants may never load, and waiting on them would always
    // burn the whole budget.
    const wanted = i => {
      const r = i.getBoundingClientRect();
      if (!(r.width > 0 && r.height > 0 && r.bottom > -innerHeight && r.top < innerHeight * 2
        && r.right > 0 && r.left < innerWidth)) return false;
      const cs = getComputedStyle(i);
      return cs.visibility !== 'hidden' && parseFloat(cs.opacity) > 0;
    };
    const pending = Array.from(document.images).filter(i => !i.complete && wanted(i));
    await Promise.race([
      Promise.all(pending.map(i => new Promise(r => {
        i.addEventListener('load', r, { once: true });
        i.addEventListener('error', r, { once: true });
      }))),
      sleep(Math.min(8000, left())),
    ]);
    mark('images:' + pending.length + ':' + pending.slice(0, 3).map(i => (i.currentSrc || i.src).slice(0, 60)).join('|'));
    try {
      await Promise.race([
        Promise.all(Array.from(document.images).filter(i => i.complete && wanted(i))
          .map(i => i.decode ? i.decode().catch(() => {}) : null)),
        sleep(Math.min(3000, left())),
      ]);
    } catch (e) {}
    await frame(); await frame();
    mark('done');
    return marks.join(' ');
    """

    /// Loads lazy media eagerly and walks the page so scroll-triggered content appears.
    static let walkJS = """
    const sleep = ms => new Promise(r => setTimeout(r, ms));
    document.querySelectorAll('img[loading="lazy"], iframe[loading="lazy"]').forEach(e => { e.loading = 'eager'; });
    const se = document.scrollingElement || document.documentElement;
    const deadline = Date.now() + budget;
    let y = 0;
    while (y < se.scrollHeight && y < maxHeight && Date.now() < deadline) {
      window.scrollTo(0, y);
      await sleep(250);
      y += Math.max(200, window.innerHeight * 0.75);
    }
    window.scrollTo(0, se.scrollHeight);
    await sleep(500);
    return true;
    """

    /// Ends finite CSS/Web animations at their final frame, so reveals don't land mid-fade.
    static let finishAnimationsJS = """
    try {
      (document.getAnimations ? document.getAnimations() : []).forEach(a => {
        try {
          const t = a.effect && a.effect.getComputedTiming ? a.effect.getComputedTiming() : null;
          if (t && t.endTime !== Infinity && isFinite(t.endTime)) a.finish();
        } catch (e) {}
      });
    } catch (e) {}
    return true;
    """

    /// Scrolls to `y`, waits for paint, returns the scroll position actually reached.
    static let scrollJS = """
    window.scrollTo(0, y);
    await new Promise(r => setTimeout(r, 160));
    await Promise.race([
      new Promise(r => requestAnimationFrame(() => requestAnimationFrame(() => r()))),
      new Promise(r => setTimeout(r, 200)),
    ]);
    return window.scrollY;
    """

    /// Hides fixed elements and stuck sticky ones, so headers don't repeat down the stitched page.
    static let hideFloatingJS = """
    document.querySelectorAll('body *').forEach(el => {
      const cs = getComputedStyle(el);
      if (cs.position === 'fixed') {
        el.setAttribute('data-cue-hidden', el.style.visibility || '');
        el.style.setProperty('visibility', 'hidden', 'important');
      } else if (cs.position === 'sticky') {
        const top = parseFloat(cs.top);
        if (isFinite(top) && Math.abs(el.getBoundingClientRect().top - top) < 1.5) {
          el.setAttribute('data-cue-hidden', el.style.visibility || '');
          el.style.setProperty('visibility', 'hidden', 'important');
        }
      }
    });
    return true;
    """

    static let restoreFloatingJS = """
    document.querySelectorAll('[data-cue-hidden]').forEach(el => {
      const v = el.getAttribute('data-cue-hidden');
      el.style.visibility = v;
      el.removeAttribute('data-cue-hidden');
    });
    return true;
    """

    /// Best-effort removal of common chat launchers and cookie banners.
    func hideSource() -> String? {
        var selectors: [String] = []
        if hideChat {
            selectors += [
                "#intercom-container", ".intercom-lightweight-app", ".intercom-launcher",
                "#drift-widget", "#hubspot-messages-iframe-container", "#crisp-chatbox",
                "#tawkchat-container", ".tawk-min-container", "#launcher",
                "[id*='chat-widget']", "[class*='chat-widget']", "[id*='livechat']",
            ]
        }
        if hideCookies {
            selectors += [
                "#onetrust-consent-sdk", "#onetrust-banner-sdk", "#CybotCookiebotDialog",
                "#usercentrics-root", ".cky-consent-container", ".cc-window",
                "#cookie-banner", "#cookie-consent", "[id*='cookie-banner']",
                "[class*='cookie-banner']", "[id*='cookie-consent']", "[class*='cookie-consent']",
                "[id*='consent-banner']",
            ]
        }
        guard !selectors.isEmpty else { return nil }
        let sel = selectors.joined(separator: ",")
            .replacingOccurrences(of: "\\", with: "\\\\")
            .replacingOccurrences(of: "'", with: "\\'")
        return "try { document.querySelectorAll('\(sel)').forEach(n => n.remove()); } catch (e) {} return true;"
    }

    // MARK: flow

    func trace(_ s: String) {
        if ProcessInfo.processInfo.environment["CUE_TRACE"] != nil {
            FileHandle.standardError.write("[webshot \(String(format: "%.2f", now()))] \(s)\n".data(using: .utf8) ?? Data())
        }
    }

    @discardableResult
    func js(_ source: String, _ args: [String: Any] = [:]) async -> Any? {
        // Script errors on a hostile page shouldn't abort the capture; the snapshot still works.
        trace("js begin \(source.prefix(40))")
        do {
            let r = try await web.callAsyncJavaScript(source, arguments: args, in: nil, contentWorld: .page)
            trace("js end")
            return r
        } catch {
            trace("js error \(error)")
            return nil
        }
    }

    func run() async {
        trace("run")
        do {
            try await withCheckedThrowingContinuation { (c: CheckedContinuation<Void, Error>) in
                navigation = c
            }
        } catch {
            fail("The page failed to load: \(error.localizedDescription). Check the address and your connection.")
        }
        // Generous first wait: slow connections get up to 25s to finish loading.
        trace("settle: \(String(describing: await js(Self.settleJS, ["budget": 25000, "quiet": 1200])))")
        if let h = hideSource() { await js(h) }
        if full {
            await js(Self.walkJS, ["budget": 30000, "maxHeight": Double(Self.maxPageHeight)])
            // Content the walk revealed (lazy images, infinite sections) gets its own settle.
            await js(Self.settleJS, ["budget": 12000, "quiet": 800])
            if let h = hideSource() { await js(h) }
        }
        await js(Self.finishAnimationsJS)
        _ = await js(Self.scrollJS, ["y": 0])
        try? await Task.sleep(nanoseconds: 300_000_000)
        await js(Self.finishAnimationsJS)

        let image: CGImage
        if full {
            image = await stitched()
        } else {
            guard let tile = await tile() else { fail("The page could not be rendered.") }
            image = tile
        }
        write(image)
    }

    /// The visible viewport as a bitmap at the display's pixel density.
    func tile() async -> CGImage? {
        let cfg = WKSnapshotConfiguration()
        cfg.rect = web.bounds
        cfg.afterScreenUpdates = true
        guard let img = try? await web.takeSnapshot(configuration: cfg) else { return nil }
        var rect = NSRect(origin: .zero, size: img.size)
        return img.cgImage(forProposedRect: &rect, context: nil, hints: nil)
    }

    func stitched() async -> CGImage {
        let measured = (await js("return (document.scrollingElement || document.documentElement).scrollHeight;") as? NSNumber)?.doubleValue ?? Double(viewport)
        let pageH = min(max(CGFloat(measured), viewport), Self.maxPageHeight)
        guard let first = await tile() else { fail("The page could not be rendered.") }
        let scale = CGFloat(first.width) / width
        let (pw, ph) = (first.width, Int((pageH * scale).rounded()))
        guard let ctx = CGContext(
            data: nil, width: pw, height: ph, bitsPerComponent: 8, bytesPerRow: 0,
            space: CGColorSpace(name: CGColorSpace.sRGB) ?? CGColorSpaceCreateDeviceRGB(),
            bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)
        else { fail("Not enough memory to stitch a \(pw)×\(ph) page.") }
        /// Draw a tile whose top sits `y` points down the page (CG's origin is bottom-left).
        func place(_ img: CGImage, at y: CGFloat) {
            let h = CGFloat(img.height)
            ctx.draw(img, in: CGRect(x: 0, y: CGFloat(ph) - y * scale - h, width: CGFloat(img.width), height: h))
        }
        place(first, at: 0)
        var next = viewport
        var hidden = false
        while next < pageH {
            let reached = CGFloat((await js(Self.scrollJS, ["y": Double(next)]) as? NSNumber)?.doubleValue ?? Double(next))
            if !hidden {
                await js(Self.hideFloatingJS)
                hidden = true
            }
            await js(Self.finishAnimationsJS)
            guard let t = await tile() else { break }
            place(t, at: reached)
            // The page stopped scrolling (scroll container, or height shrank): nothing below.
            if reached + 1 < next { break }
            next = reached + viewport
        }
        await js(Self.restoreFloatingJS)
        guard let image = ctx.makeImage() else { fail("The stitched page could not be encoded.") }
        return image
    }

    func write(_ image: CGImage) {
        let rep = NSBitmapImageRep(cgImage: image)
        guard let png = rep.representation(using: .png, properties: [:]) else {
            fail("The page could not be encoded as PNG.")
        }
        do { try png.write(to: URL(fileURLWithPath: out)) } catch { fail("Cannot write \(out): \(error.localizedDescription)") }
        emit(["event": "webshot", "path": out, "width": image.width, "height": image.height])
        exit(0)
    }

    // MARK: navigation

    func webView(_ webView: WKWebView, didFinish navigation: WKNavigation!) {
        self.navigation?.resume()
        self.navigation = nil
    }
    func webView(_ webView: WKWebView, didFail navigation: WKNavigation!, withError error: Error) {
        self.navigation?.resume(throwing: error)
        self.navigation = nil
    }
    func webView(_ webView: WKWebView, didFailProvisionalNavigation navigation: WKNavigation!, withError error: Error) {
        self.navigation?.resume(throwing: error)
        self.navigation = nil
    }
}

var webShotKeeper: WebShot?

func runWebshot() async {
    guard let u = arg("--url"), let out = arg("--out"), let url = URL(string: u) else { fail("webshot needs a valid --url and --out") }
    let width = CGFloat(Double(arg("--width") ?? "1920") ?? 1920)
    let height = CGFloat(Double(arg("--height") ?? "1080") ?? 1080)
    let full = flag("--full")
    let dark = flag("--dark")
    let hideChat = flag("--hide-chat")
    let hideCookies = flag("--hide-cookies")
    // Every wait inside has its own budget; this is the backstop if WebKit itself hangs.
    let limit: UInt64 = full ? 120 : 60
    Task { @MainActor in
        // A launched (accessory, no Dock icon) app gets window occlusion updates; without them
        // WebKit thinks the page is hidden and stops animation frames.
        NSApp.setActivationPolicy(.accessory)
        NSApp.finishLaunching()
        let shot = WebShot(
            url: url, out: out, width: width, height: height,
            full: full, dark: dark, hideChat: hideChat, hideCookies: hideCookies)
        webShotKeeper = shot
        await shot.run()
    }
    try? await Task.sleep(nanoseconds: limit * 1_000_000_000)
    fail("Timed out after \(limit)s waiting for \(u). Try again, or turn off Scroll for very long pages.")
}

// MARK: - phone (iPhone / iPad over a cable)

/// iOS devices only appear as capture devices once a process opts in to screen-capture devices.
/// They show up a moment later as external "muxed" (video + audio) devices.
func allowScreenCaptureDevices() {
    var prop = CMIOObjectPropertyAddress(
        mSelector: CMIOObjectPropertySelector(kCMIOHardwarePropertyAllowScreenCaptureDevices),
        mScope: CMIOObjectPropertyScope(kCMIOObjectPropertyScopeGlobal),
        mElement: CMIOObjectPropertyElement(kCMIOObjectPropertyElementMain))
    var allow: UInt32 = 1
    CMIOObjectSetPropertyData(
        CMIOObjectID(kCMIOObjectSystemObject), &prop, 0, nil, UInt32(MemoryLayout<UInt32>.size), &allow)
}

func phoneDevices() -> [AVCaptureDevice] {
    AVCaptureDevice.DiscoverySession(deviceTypes: [.external], mediaType: .muxed, position: .unspecified)
        .devices.filter { $0.modelID == "iOS Device" || $0.manufacturer.hasPrefix("Apple") }
}

/// The phone with this id. Waits up to 4s: devices are published a moment after the opt-in.
func findPhone(_ id: String) async -> AVCaptureDevice? {
    allowScreenCaptureDevices()
    for _ in 0..<40 {
        if let d = phoneDevices().first(where: { $0.uniqueID == id }) { return d }
        try? await Task.sleep(nanoseconds: 100_000_000)
    }
    return nil
}

let phoneMissing =
    "The iPhone is no longer connected. Plug it in with a cable, unlock it and tap Trust, then try again."

/// macOS files an iPhone's screen under Camera access.
func requirePhoneAccess() async {
    if await !AVCaptureDevice.requestAccess(for: .video) {
        fail("Cue needs Camera access to read the iPhone's screen. Allow Cue in System Settings > Privacy & Security > Camera, then try again.")
    }
}

/// Emits {"event":"phones","devices":[{"id","name"}]} whenever the set of connected iOS devices
/// changes. Runs until stdin closes.
func runPhoneWatch() async {
    allowScreenCaptureDevices()
    DispatchQueue.global().async {
        while readLine() != nil {}
        exit(0)
    }
    var last: [[String: String]]?
    var polls = 0
    while true {
        let cur = phoneDevices().map { ["id": $0.uniqueID, "name": $0.localizedName] }
        // Hold the first, usually empty, answer back until devices had time to be published.
        if cur != last ?? [["id": ""]], !cur.isEmpty || last != nil || polls >= 4 {
            emit(["event": "phones", "devices": cur])
            last = cur
        }
        polls += 1
        try? await Task.sleep(nanoseconds: 500_000_000)
    }
}

func writePNG(_ img: CGImage, to out: String) throws {
    let url = URL(fileURLWithPath: out) as CFURL
    guard let dest = CGImageDestinationCreateWithURL(url, "public.png" as CFString, 1, nil) else {
        throw HelperError(message: "Could not create \(out).")
    }
    CGImageDestinationAddImage(dest, img, nil)
    guard CGImageDestinationFinalize(dest) else { throw HelperError(message: "Could not write \(out).") }
}

/// A sample's time on the host clock, whatever clock its capture session runs on.
func hostTime(_ sb: CMSampleBuffer, _ session: AVCaptureSession) -> CMTime {
    let pts = CMSampleBufferGetPresentationTimeStamp(sb)
    guard let clock = session.synchronizationClock else { return pts }
    return CMSyncConvertTime(pts, from: clock, to: CMClockGetHostTimeClock())
}

/// A copy of `sb` with every timestamp moved by `delta`.
func shiftTiming(_ sb: CMSampleBuffer, by delta: CMTime) -> CMSampleBuffer? {
    var count: CMItemCount = 0
    CMSampleBufferGetSampleTimingInfoArray(sb, entryCount: 0, arrayToFill: nil, entriesNeededOut: &count)
    if count == 0 { return sb }
    var info = [CMSampleTimingInfo](repeating: CMSampleTimingInfo(), count: count)
    CMSampleBufferGetSampleTimingInfoArray(sb, entryCount: count, arrayToFill: &info, entriesNeededOut: &count)
    for k in 0..<count {
        info[k].presentationTimeStamp = CMTimeAdd(info[k].presentationTimeStamp, delta)
        if info[k].decodeTimeStamp.isValid {
            info[k].decodeTimeStamp = CMTimeAdd(info[k].decodeTimeStamp, delta)
        }
    }
    var out: CMSampleBuffer?
    CMSampleBufferCreateCopyWithNewTiming(
        allocator: nil, sampleBuffer: sb, sampleTimingEntryCount: count, sampleTimingArray: &info,
        sampleBufferOut: &out)
    return out
}

func runPhoneScreenshot(_ id: String, out: String) async {
    await requirePhoneAccess()
    guard let dev = await findPhone(id) else { fail(phoneMissing) }
    let session = AVCaptureSession()
    guard let input = try? AVCaptureDeviceInput(device: dev), session.canAddInput(input) else {
        fail("Could not open \(dev.localizedName). Unlock it, close other apps recording it (QuickTime), then try again.")
    }
    session.addInput(input)
    let output = AVCaptureVideoDataOutput()
    output.videoSettings = [kCVPixelBufferPixelFormatTypeKey as String: kCVPixelFormatType_32BGRA]
    final class Latest: NSObject, AVCaptureVideoDataOutputSampleBufferDelegate {
        let lock = NSLock()
        var frame: CVPixelBuffer?
        func captureOutput(_ o: AVCaptureOutput, didOutput sb: CMSampleBuffer, from c: AVCaptureConnection) {
            guard let pb = CMSampleBufferGetImageBuffer(sb) else { return }
            lock.lock(); frame = pb; lock.unlock()
        }
        func take() -> CVPixelBuffer? {
            lock.lock(); defer { lock.unlock() }
            return frame
        }
    }
    let latest = Latest()
    output.setSampleBufferDelegate(latest, queue: DispatchQueue(label: "phone.shot"))
    guard session.canAddOutput(output) else { fail("Cannot read frames from \(dev.localizedName).") }
    session.addOutput(output)
    session.startRunning()
    var waited = 0
    while latest.take() == nil {
        if waited >= 100 {
            fail("\(dev.localizedName) sent no picture within 10s. Unlock it and keep it awake, then try again.")
        }
        try? await Task.sleep(nanoseconds: 100_000_000)
        waited += 1
    }
    // The stream's first frames can still be settling; take one a moment later.
    try? await Task.sleep(nanoseconds: 350_000_000)
    session.stopRunning()
    guard let pb = latest.take() else { fail("\(dev.localizedName) stopped sending its screen.") }
    let image = CIImage(cvPixelBuffer: pb)
    guard let cg = CIContext().createCGImage(image, from: image.extent) else {
        fail("Could not read the iPhone's frame. Nothing was saved; try again.")
    }
    do {
        try writePNG(cg, to: out)
    } catch let e as HelperError {
        fail(e.message)
    } catch {
        fail("Screenshot failed: \(error.localizedDescription)")
    }
    emit(["event": "screenshot", "path": out, "width": cg.width, "height": cg.height])
}

/// Records an iOS device's screen (and optionally its audio and a Mac microphone) to screen.mp4.
/// The cable carries no touch data, so each frame's changed region is logged instead; Cue infers
/// taps from that for auto zoom.
final class PhoneRecorder: NSObject, AVCaptureVideoDataOutputSampleBufferDelegate,
    AVCaptureAudioDataOutputSampleBufferDelegate
{
    let dir: URL
    let device: AVCaptureDevice
    let wantAudio: Bool
    let micId: String?
    let q = DispatchQueue(label: "rec.phone")
    let session = AVCaptureSession()
    var micSession: AVCaptureSession?
    var phoneAudioOut: AVCaptureAudioDataOutput?
    var micOut: AVCaptureAudioDataOutput?

    var writer: AVAssetWriter?
    var vIn: AVAssetWriterInput?
    var adaptor: AVAssetWriterInputPixelBufferAdaptor?
    var audioIn: AVAssetWriterInput?
    var micIn: AVAssetWriterInput?
    var width = 0
    var height = 0
    var t0: Double = 0
    var lastPTS = CMTime.invalid
    var failure: String?
    let ci = CIContext()

    var paused = false
    var pauseStart: Double = 0
    var offset: Double = 0

    // Coarse luma grid of the previous frame, for the activity log.
    var grid: [UInt8] = []
    var gridW = 0
    var gridH = 0
    var activity: [[String: Any]] = []

    init(dir: URL, device: AVCaptureDevice, audio: Bool, micId: String?) {
        self.dir = dir
        self.device = device
        self.wantAudio = audio
        self.micId = micId
    }

    func start() throws {
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        let input = try AVCaptureDeviceInput(device: device)
        guard session.canAddInput(input) else {
            throw HelperError(message: "Cannot open \(device.localizedName). Close other apps recording it (QuickTime), then try again.")
        }
        session.beginConfiguration()
        session.addInput(input)
        let video = AVCaptureVideoDataOutput()
        video.alwaysDiscardsLateVideoFrames = false
        video.videoSettings = [
            kCVPixelBufferPixelFormatTypeKey as String: kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange
        ]
        video.setSampleBufferDelegate(self, queue: q)
        guard session.canAddOutput(video) else {
            throw HelperError(message: "Cannot read frames from \(device.localizedName).")
        }
        session.addOutput(video)
        if wantAudio {
            let audio = AVCaptureAudioDataOutput()
            audio.setSampleBufferDelegate(self, queue: q)
            if session.canAddOutput(audio) {
                session.addOutput(audio)
                phoneAudioOut = audio
            }
        }
        session.commitConfiguration()
        if let id = micId {
            guard let mic = AVCaptureDevice(uniqueID: id) else {
                throw HelperError(message: "Microphone '\(id)' not found. Pick another microphone in the capture bar.")
            }
            let s = AVCaptureSession()
            let micInput = try AVCaptureDeviceInput(device: mic)
            guard s.canAddInput(micInput) else {
                throw HelperError(message: "Cannot use microphone '\(mic.localizedName)'.")
            }
            s.addInput(micInput)
            let out = AVCaptureAudioDataOutput()
            out.setSampleBufferDelegate(self, queue: q)
            guard s.canAddOutput(out) else {
                throw HelperError(message: "Cannot read audio from '\(mic.localizedName)'.")
            }
            s.addOutput(out)
            micOut = out
            micSession = s
            s.startRunning()
        }
        session.startRunning()
    }

    /// Whether the first frame has arrived (the file is open), or why it never will.
    func state() -> (live: Bool, failure: String?) {
        q.sync { (writer != nil, failure) }
    }

    /// Runs on `q`.
    func openWriter(_ pb: CVPixelBuffer, at pts: CMTime) throws {
        width = CVPixelBufferGetWidth(pb) & ~1
        height = CVPixelBufferGetHeight(pb) & ~1
        let url = dir.appendingPathComponent("screen.mp4")
        try? FileManager.default.removeItem(at: url)
        let w = try AVAssetWriter(outputURL: url, fileType: .mp4)
        let v = AVAssetWriterInput(
            mediaType: .video,
            outputSettings: [
                AVVideoCodecKey: AVVideoCodecType.hevc, AVVideoWidthKey: width, AVVideoHeightKey: height,
                AVVideoColorPropertiesKey: [
                    AVVideoColorPrimariesKey: AVVideoColorPrimaries_ITU_R_709_2,
                    AVVideoTransferFunctionKey: AVVideoTransferFunction_ITU_R_709_2,
                    AVVideoYCbCrMatrixKey: AVVideoYCbCrMatrix_ITU_R_709_2,
                ],
                AVVideoCompressionPropertiesKey: [
                    AVVideoAverageBitRateKey: min(30_000_000, max(6_000_000, width * height * 2)),
                    AVVideoExpectedSourceFrameRateKey: 60,
                    AVVideoMaxKeyFrameIntervalKey: 120,
                    AVVideoAllowFrameReorderingKey: false,
                    kVTCompressionPropertyKey_RealTime as String: true,
                ],
            ])
        v.expectsMediaDataInRealTime = true
        w.add(v)
        adaptor = AVAssetWriterInputPixelBufferAdaptor(
            assetWriterInput: v,
            sourcePixelBufferAttributes: [
                kCVPixelBufferPixelFormatTypeKey as String: kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange,
                kCVPixelBufferWidthKey as String: width, kCVPixelBufferHeightKey as String: height,
            ])
        let aset: [String: Any] = [
            AVFormatIDKey: kAudioFormatMPEG4AAC, AVNumberOfChannelsKey: 2, AVSampleRateKey: 48000,
            AVEncoderBitRateKey: 160_000,
        ]
        if phoneAudioOut != nil {
            let a = AVAssetWriterInput(mediaType: .audio, outputSettings: aset)
            a.expectsMediaDataInRealTime = true
            w.add(a)
            audioIn = a
        }
        if micOut != nil {
            let m = AVAssetWriterInput(mediaType: .audio, outputSettings: aset)
            m.expectsMediaDataInRealTime = true
            w.add(m)
            micIn = m
        }
        guard w.startWriting() else {
            throw HelperError(message: "Could not start writing \(url.path): \(w.error?.localizedDescription ?? "unknown error").")
        }
        w.startSession(atSourceTime: pts)
        t0 = pts.seconds
        vIn = v
        writer = w
    }

    /// The frame at the file's size. A rotated phone sends a different shape; that is fitted
    /// inside the original frame on black so the file keeps one size.
    func fitted(_ pb: CVPixelBuffer) -> CVPixelBuffer? {
        if CVPixelBufferGetWidth(pb) & ~1 == width, CVPixelBufferGetHeight(pb) & ~1 == height { return pb }
        guard let pool = adaptor?.pixelBufferPool else { return nil }
        var made: CVPixelBuffer?
        CVPixelBufferPoolCreatePixelBuffer(nil, pool, &made)
        guard let out = made else { return nil }
        let src = CIImage(cvPixelBuffer: pb)
        let k = min(CGFloat(width) / src.extent.width, CGFloat(height) / src.extent.height)
        let placed = src.transformed(by: CGAffineTransform(scaleX: k, y: k)).transformed(
            by: CGAffineTransform(
                translationX: (CGFloat(width) - src.extent.width * k) / 2,
                y: (CGFloat(height) - src.extent.height * k) / 2))
        let bounds = CGRect(x: 0, y: 0, width: width, height: height)
        ci.render(
            placed.composited(over: CIImage(color: .black).cropped(to: bounds)), to: out, bounds: bounds,
            colorSpace: nil)
        return out
    }

    /// Log where this frame differs from the last one: changed share of the screen, the
    /// centroid of the change and its bounding box, all normalised to 0..1. Runs on `q`.
    func measure(_ pb: CVPixelBuffer, at t: Double) {
        guard CVPixelBufferGetPlaneCount(pb) >= 1,
            CVPixelBufferLockBaseAddress(pb, .readOnly) == kCVReturnSuccess
        else { return }
        defer { CVPixelBufferUnlockBaseAddress(pb, .readOnly) }
        guard let base = CVPixelBufferGetBaseAddressOfPlane(pb, 0)?.assumingMemoryBound(to: UInt8.self)
        else { return }
        let w = CVPixelBufferGetWidthOfPlane(pb, 0), h = CVPixelBufferGetHeightOfPlane(pb, 0)
        let row = CVPixelBufferGetBytesPerRowOfPlane(pb, 0)
        guard w >= 64, h >= 64 else { return }
        let gw = 32
        let gh = max(8, min(96, Int((Double(gw) * Double(h) / Double(w)).rounded())))
        var next = [UInt8](repeating: 0, count: gw * gh)
        for gy in 0..<gh {
            for gx in 0..<gw {
                // Nine taps spread over the cell.
                var sum = 0
                for sy in 0..<3 {
                    let y = min(h - 1, (gy * 6 + sy * 2 + 1) * h / (gh * 6))
                    for sx in 0..<3 {
                        let x = min(w - 1, (gx * 6 + sx * 2 + 1) * w / (gw * 6))
                        sum += Int(base[y * row + x])
                    }
                }
                next[gy * gw + gx] = UInt8(sum / 9)
            }
        }
        let prev = grid
        let comparable = gridW == gw && gridH == gh
        grid = next
        gridW = gw
        gridH = gh
        guard comparable else { return }
        var n = 0
        var sx = 0.0, sy = 0.0, weight = 0.0
        var minX = gw, maxX = -1, minY = gh, maxY = -1
        for i in 0..<next.count {
            let d = abs(Int(next[i]) - Int(prev[i]))
            if d <= 12 { continue }
            let x = i % gw, y = i / gw
            n += 1
            sx += (Double(x) + 0.5) * Double(d)
            sy += (Double(y) + 0.5) * Double(d)
            weight += Double(d)
            minX = min(minX, x); maxX = max(maxX, x)
            minY = min(minY, y); maxY = max(maxY, y)
        }
        guard n > 0 else { return }
        activity.append([
            "t": t, "a": Double(n) / Double(next.count),
            "x": sx / weight / Double(gw), "y": sy / weight / Double(gh),
            "w": Double(maxX - minX + 1) / Double(gw), "h": Double(maxY - minY + 1) / Double(gh),
        ])
    }

    func captureOutput(_ output: AVCaptureOutput, didOutput sb: CMSampleBuffer, from c: AVCaptureConnection) {
        guard sb.isValid, !paused, failure == nil else { return }
        if output === phoneAudioOut {
            audio(sb, into: audioIn, from: session)
        } else if output === micOut, let s = micSession {
            audio(sb, into: micIn, from: s)
        } else {
            video(sb)
        }
    }

    func video(_ sb: CMSampleBuffer) {
        guard let pb = CMSampleBufferGetImageBuffer(sb) else { return }
        let pts = CMTimeSubtract(
            hostTime(sb, session), CMTime(seconds: offset, preferredTimescale: 1_000_000_000))
        if writer == nil {
            do {
                try openWriter(pb, at: pts)
            } catch let e as HelperError {
                failure = e.message
                return
            } catch {
                failure = "Could not create the recording file: \(error.localizedDescription)"
                return
            }
        }
        guard let w = writer, let v = vIn, let adaptor else { return }
        if w.status == .failed {
            failure = "Recording stopped early: \(w.error?.localizedDescription ?? "the file could not be written"). What was captured so far is kept."
            return
        }
        if lastPTS.isValid, pts <= lastPTS { return }
        guard v.isReadyForMoreMediaData, let frame = fitted(pb) else { return }
        if adaptor.append(frame, withPresentationTime: pts) {
            lastPTS = pts
            measure(pb, at: pts.seconds - t0)
        }
    }

    func audio(_ sb: CMSampleBuffer, into input: AVAssetWriterInput?, from s: AVCaptureSession) {
        guard writer?.status == .writing, let input, input.isReadyForMoreMediaData else { return }
        let pts = CMSampleBufferGetPresentationTimeStamp(sb)
        let delta = CMTimeSubtract(
            CMTimeSubtract(hostTime(sb, s), pts), CMTime(seconds: offset, preferredTimescale: 1_000_000_000))
        guard let out = shiftTiming(sb, by: delta),
            CMSampleBufferGetPresentationTimeStamp(out).seconds >= t0
        else { return }
        input.append(out)
    }

    func pause() {
        q.async {
            if !self.paused {
                self.paused = true
                self.pauseStart = now()
            }
        }
    }

    func resume() {
        q.async {
            if self.paused {
                self.offset += now() - self.pauseStart
                self.paused = false
            }
        }
    }

    func stop() async {
        session.stopRunning()
        micSession?.stopRunning()
        await withCheckedContinuation { (cont: CheckedContinuation<Void, Never>) in
            q.async {
                guard let w = self.writer, w.status == .writing else { return cont.resume() }
                self.vIn?.markAsFinished()
                self.audioIn?.markAsFinished()
                self.micIn?.markAsFinished()
                if self.lastPTS.isValid { w.endSession(atSourceTime: self.lastPTS) }
                w.finishWriting { cont.resume() }
            }
        }
        // iPhones render at 3x; points keep the editor's touch indicator a sensible size.
        let meta: [String: Any] = [
            "width": width, "height": height, "scale": 3, "fps": 60,
            "points_w": Double(width) / 3, "points_h": Double(height) / 3,
            "camera_offset": 0, "has_camera": false,
            "has_system_audio": audioIn != nil, "has_mic": micIn != nil,
        ]
        let blob: [String: Any] = ["meta": meta, "events": [[String: Any]](), "activity": activity]
        if let d = try? JSONSerialization.data(withJSONObject: blob) {
            try? d.write(to: dir.appendingPathComponent("cursor.json"))
        }
        if let f = failure { fail(f) }
        emit(["event": "stopped", "dir": dir.path, "events": activity.count])
    }
}

/// Block until "stop" arrives on stdin (or it closes, or SIGINT), relaying pause and resume.
func awaitStop(pause: @escaping () -> Void, resume: @escaping () -> Void) async {
    let stopper = DispatchSemaphore(value: 0)
    signal(SIGINT, SIG_IGN)
    let sig = DispatchSource.makeSignalSource(signal: SIGINT, queue: .main)
    sig.setEventHandler { stopper.signal() }
    sig.resume()
    DispatchQueue.global().async {
        while let line = readLine() {
            switch line.trimmingCharacters(in: .whitespaces) {
            case "stop": stopper.signal(); return
            case "pause": pause()
            case "resume": resume()
            default: break
            }
        }
        stopper.signal()
    }
    await withCheckedContinuation { (c: CheckedContinuation<Void, Never>) in
        DispatchQueue.global().async { stopper.wait(); c.resume() }
    }
}

func runPhoneRecord(_ id: String, out: String) async {
    await requirePhoneAccess()
    guard let dev = await findPhone(id) else { fail(phoneMissing) }
    let rec = PhoneRecorder(
        dir: URL(fileURLWithPath: out), device: dev, audio: flag("--system-audio"), micId: arg("--mic"))
    do {
        try rec.start()
    } catch let e as HelperError {
        fail(e.message)
    } catch {
        fail("Could not start recording \(dev.localizedName): \(error.localizedDescription). Unlock it and close other apps recording it, then try again.")
    }
    var waited = 0
    while true {
        let s = rec.state()
        if let f = s.failure { fail(f) }
        if s.live { break }
        if waited >= 100 {
            fail("\(dev.localizedName) sent no picture within 10s. Unlock it and keep it awake, then try again.")
        }
        try? await Task.sleep(nanoseconds: 100_000_000)
        waited += 1
    }
    emit(["event": "started", "width": rec.width, "height": rec.height])
    await awaitStop(pause: rec.pause, resume: rec.resume)
    await rec.stop()
}

// MARK: - transcribe

/// Transcribe an audio file on device with SpeechTranscriber, word by word with timings.
func runTranscribe() async {
    guard let path = arg("--in") else { fail("transcribe needs --in AUDIO") }
    guard #available(macOS 26.0, *) else {
        fail("Transcripts need macOS 26 or later; this Mac's speech model is too old.")
    }
    let url = URL(fileURLWithPath: path)
    let wanted = arg("--locale").map { Locale(identifier: $0) } ?? Locale.current
    guard SpeechTranscriber.isAvailable else {
        fail("On-device speech recognition isn't available on this Mac.")
    }
    guard let locale = await SpeechTranscriber.supportedLocale(equivalentTo: wanted) else {
        fail("Speech recognition doesn't support \(wanted.identifier). Pick another language and try again.")
    }
    let transcriber = SpeechTranscriber(
        locale: locale,
        transcriptionOptions: [],
        reportingOptions: [],
        attributeOptions: [.audioTimeRange]
    )
    do {
        if let req = try await AssetInventory.assetInstallationRequest(supporting: [transcriber]) {
            emit(["event": "progress", "stage": "download", "fraction": 0.0])
            try await req.downloadAndInstall()
        }
        let file = try AVAudioFile(forReading: url)
        let total = Double(file.length) / file.processingFormat.sampleRate
        let analyzer = SpeechAnalyzer(modules: [transcriber])
        let collect = Task { () throws -> [[String: Any]] in
            var words: [[String: Any]] = []
            for try await result in transcriber.results {
                for run in result.text.runs {
                    guard let range = run.audioTimeRange else { continue }
                    let text = String(result.text[run.range].characters)
                        .trimmingCharacters(in: .whitespacesAndNewlines)
                    if text.isEmpty { continue }
                    let start = range.start.seconds
                    let end = range.end.seconds
                    words.append(["text": text, "start": start, "end": end])
                    if total > 0 {
                        emit(["event": "progress", "stage": "transcribe", "fraction": min(1.0, end / total)])
                    }
                }
            }
            return words
        }
        if let last = try await analyzer.analyzeSequence(from: file) {
            try await analyzer.finalizeAndFinish(through: last)
        } else {
            try await analyzer.cancelAndFinishNow()
        }
        let words = try await collect.value
        emit(["event": "transcript", "locale": locale.identifier, "words": words])
    } catch {
        fail("Transcription failed: \(error.localizedDescription)")
    }
}

// MARK: - listen

/// Microphone samples as PCM buffers, from the same capture path the recorder uses (so any
/// microphone picked in the bar works, not only the system default).
final class MicTap: NSObject, AVCaptureAudioDataOutputSampleBufferDelegate {
    let session = AVCaptureSession()
    let q = DispatchQueue(label: "listen.mic")
    var onBuffer: ((AVAudioPCMBuffer) -> Void)?

    init(micId: String?) throws {
        super.init()
        let device = micId.flatMap { id in micDevices().first(where: { $0.uniqueID == id }) }
            ?? AVCaptureDevice.default(for: .audio)
        guard let device else {
            throw HelperError(message: "No microphone found. Connect one and start the recording again.")
        }
        let input = try AVCaptureDeviceInput(device: device)
        guard session.canAddInput(input) else {
            throw HelperError(message: "\(device.localizedName) is busy or unavailable.")
        }
        session.addInput(input)
        let out = AVCaptureAudioDataOutput()
        out.audioSettings = [
            AVFormatIDKey: kAudioFormatLinearPCM,
            AVLinearPCMBitDepthKey: 32,
            AVLinearPCMIsFloatKey: true,
            AVLinearPCMIsNonInterleaved: true,
        ]
        out.setSampleBufferDelegate(self, queue: q)
        guard session.canAddOutput(out) else {
            throw HelperError(message: "Could not read audio from \(device.localizedName).")
        }
        session.addOutput(out)
    }

    func captureOutput(_ output: AVCaptureOutput, didOutput sb: CMSampleBuffer, from c: AVCaptureConnection) {
        guard let fd = CMSampleBufferGetFormatDescription(sb),
            let asbd = CMAudioFormatDescriptionGetStreamBasicDescription(fd),
            let fmt = AVAudioFormat(streamDescription: asbd)
        else { return }
        let frames = AVAudioFrameCount(CMSampleBufferGetNumSamples(sb))
        guard frames > 0, let buf = AVAudioPCMBuffer(pcmFormat: fmt, frameCapacity: frames) else { return }
        buf.frameLength = frames
        let st = CMSampleBufferCopyPCMDataIntoAudioBufferList(
            sb, at: 0, frameCount: Int32(frames), into: buf.mutableAudioBufferList)
        if st == noErr { onBuffer?(buf) }
    }
}

/// Transcribe the microphone live for the teleprompter until stdin closes. In the Mac's own
/// language (falling back to en-US) unless --locale says otherwise; --hint lists the script's
/// words so the recogniser favours them.
/// Emits {"event":"ready"}, {"event":"heard","text":"...","final":bool} as words come in (a
/// final result settles its words; a non-final one is the current guess and replaces the last
/// guess), and {"event":"level","level":0..1} about 20 times a second.
func runListen() async {
    guard #available(macOS 26.0, *) else {
        fail("The teleprompter needs macOS 26 or later to follow your voice.")
    }
    let wanted = arg("--locale").map { Locale(identifier: $0) } ?? Locale.current
    let supported = await DictationTranscriber.supportedLocale(equivalentTo: wanted)
    let fallback = await DictationTranscriber.supportedLocale(equivalentTo: Locale(identifier: "en-US"))
    guard let locale = supported ?? fallback else {
        fail("Speech recognition doesn't support \(wanted.identifier), so the teleprompter can't follow your voice.")
    }
    // The dictation model, not SpeechTranscriber: measured on the same audio, it reports a new
    // word about every 0.25 s, ~0.6 s after it's spoken, where SpeechTranscriber (even with
    // .fastResults) batches words into ~1 s bursts that trail speech by over a second.
    let transcriber = DictationTranscriber(
        locale: locale,
        contentHints: [],
        transcriptionOptions: [],
        reportingOptions: [.volatileResults, .frequentFinalization],
        attributeOptions: []
    )
    do {
        if let req = try await AssetInventory.assetInstallationRequest(supporting: [transcriber]) {
            emit(["event": "progress", "stage": "download", "fraction": 0.0])
            try await req.downloadAndInstall()
        }
        guard let format = await SpeechAnalyzer.bestAvailableAudioFormat(compatibleWith: [transcriber])
        else { fail("The speech model reported no audio format it can read.") }

        let mic = try MicTap(micId: arg("--mic"))
        let (inputs, feed) = AsyncStream<AnalyzerInput>.makeStream()
        var lastLevel = 0.0
        var converter: AVAudioConverter?
        mic.onBuffer = { buf in
            // Loudness for the notch's meter.
            if let ch = buf.floatChannelData?[0] {
                var sum: Float = 0
                for i in 0..<Int(buf.frameLength) { sum += ch[i] * ch[i] }
                let rms = sqrt(sum / Float(buf.frameLength))
                let db = 20 * log10(max(rms, 1e-6))
                let t = now()
                if t - lastLevel > 0.05 {
                    lastLevel = t
                    emit(["event": "level", "level": Double(max(0, min(1, (db + 55) / 45)))])
                }
            }
            if converter?.inputFormat != buf.format {
                converter = AVAudioConverter(from: buf.format, to: format)
            }
            guard let conv = converter else { return }
            let ratio = format.sampleRate / buf.format.sampleRate
            let cap = AVAudioFrameCount(Double(buf.frameLength) * ratio) + 64
            guard let out = AVAudioPCMBuffer(pcmFormat: format, frameCapacity: cap) else { return }
            var given = false
            var err: NSError?
            conv.convert(to: out, error: &err) { _, status in
                if given {
                    status.pointee = .noDataNow
                    return nil
                }
                given = true
                status.pointee = .haveData
                return buf
            }
            if err == nil, out.frameLength > 0 { feed.yield(AnalyzerInput(buffer: out)) }
        }

        let analyzer = SpeechAnalyzer(modules: [transcriber])
        if let hint = arg("--hint") {
            let ctx = AnalysisContext()
            ctx.contextualStrings[.general] = hint.split(separator: " ").map(String.init)
            try await analyzer.setContext(ctx)
        }
        // Load the model now, so the first words aren't held up by it.
        try await analyzer.prepareToAnalyze(in: format)
        let collect = Task {
            for try await result in transcriber.results {
                let text = String(result.text.characters)
                emit(["event": "heard", "text": text, "final": result.isFinal])
            }
        }
        try await analyzer.start(inputSequence: inputs)
        mic.session.startRunning()
        emit(["event": "ready"])

        await awaitStop(pause: {}, resume: {})
        mic.session.stopRunning()
        feed.finish()
        await analyzer.cancelAndFinishNow()
        collect.cancel()
    } catch let e as HelperError {
        fail(e.message)
    } catch {
        fail("The teleprompter couldn't listen: \(error.localizedDescription)")
    }
}

// MARK: - main

@main
struct Main {
    static func main() async {
        setvbuf(stdout, nil, _IOLBF, 0)
        let app = NSApplication.shared  // required for NSEvent monitors
        // This process is a command helper launched by Cue, not a second user-facing app.
        // Webshot opts into accessory mode below because WebKit needs occlusion updates.
        app.setActivationPolicy(.prohibited)
        switch CommandLine.arguments.dropFirst().first {
        case "list": await runList()
        case "screenshot": await runScreenshot()
        case "ocr": await runOcr()
        case "record": await runRecord()
        case "segment": await runSegment()
        case "camera-preview": await runCameraStill()
        case "camera-stream": await runCameraStream()
        case "webshot": await runWebshot()
        case "serve": await runServe()
        case "phone-watch": await runPhoneWatch()
        case "warm-vision": runWarmVision()
        case "transcribe": await runTranscribe()
        case "listen": await runListen()
        default: fail("Usage: cue-helper list|screenshot|record|segment|camera-preview")
        }
    }
}
