// Narrow macOS platform bridge for AmazMe offline voice input.
// Links ONLY Apple system frameworks (Foundation, AVFoundation, Speech).
// Business state, ITN, shortcuts, draft conflict protection, and policy live in Blood.
import Foundation
import AVFoundation
import Speech
import Darwin

struct ProbeResult: Encodable {
    let ok: Bool
    let mic_status: String
    let apple_speech_offline: Bool
    let qwen_bin: String
    let qwen_model: String
    let qwen_ready: Bool
    let preferred_engine: String
}

struct TranscribeResult: Encodable {
    let ok: Bool
    let engine: String
    let text: String
    let error: String
}

struct LevelFrame: Encodable {
    let kind: String
    let rms: Double
    let elapsed_s: Int
}

struct FinalFrame: Encodable {
    let kind: String
    let ok: Bool
    let engine: String
    let text: String
    let error: String
}

func emitJSON<T: Encodable>(_ value: T) {
    let enc = JSONEncoder()
    if let data = try? enc.encode(value), let str = String(data: data, encoding: .utf8) {
        FileHandle.standardOutput.write(Data((str + "\n").utf8))
    }
}

func defaultQwenModelPath() -> String {
    if let env = ProcessInfo.processInfo.environment["AMAZME_VOICE_MODEL"], !env.isEmpty {
        return env
    }
    return (NSHomeDirectory() as NSString).appendingPathComponent("Model/ASR/gguf/qwen3-asr-0.6b/qwen3-asr-0.6b-Q8_0.gguf")
}

func configuredQwenBin() -> String {
    if let env = ProcessInfo.processInfo.environment["AMAZME_VOICE_BIN"], !env.isEmpty {
        return env
    }
    return ""
}

func qwenReady(_ bin: String, _ model: String) -> Bool {
    guard !bin.isEmpty, !model.isEmpty else { return false }
    let fm = FileManager.default
    return fm.isExecutableFile(atPath: bin) && fm.isReadableFile(atPath: model)
}

func appleSpeechOfflineAvailable(localeId: String) -> Bool {
    guard let rec = SFSpeechRecognizer(locale: Locale(identifier: localeId)) else { return false }
    return rec.supportsOnDeviceRecognition
}

func micAuthString() -> String {
    switch AVCaptureDevice.authorizationStatus(for: .audio) {
    case .authorized: return "authorized"
    case .notDetermined: return "not_determined"
    case .denied: return "denied"
    case .restricted: return "restricted"
    @unknown default: return "unknown"
    }
}

func runQwenASR(bin: String, model: String, wavPath: String) -> TranscribeResult {
    let proc = Process()
    proc.executableURL = URL(fileURLWithPath: bin)
    proc.arguments = ["--model", model, "--wav", wavPath]
    let outPipe = Pipe()
    let errPipe = Pipe()
    proc.standardOutput = outPipe
    proc.standardError = errPipe
    do {
        try proc.run()
    } catch {
        return TranscribeResult(ok: false, engine: "qwen3-asr", text: "", error: "无法启动本地 Qwen3-ASR 进程：\(error.localizedDescription)")
    }
    proc.waitUntilExit()
    let outData = outPipe.fileHandleForReading.readDataToEndOfFile()
    let raw = String(data: outData, encoding: .utf8)?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
    if proc.terminationStatus != 0 {
        let errData = errPipe.fileHandleForReading.readDataToEndOfFile()
        let errText = String(data: errData, encoding: .utf8)?.trimmingCharacters(in: .whitespacesAndNewlines) ?? "exit \(proc.terminationStatus)"
        return TranscribeResult(ok: false, engine: "qwen3-asr", text: "", error: errText)
    }
    // Support either plain text output or single-line JSON {"text":"..."}.
    if raw.hasPrefix("{"), let d = raw.data(using: .utf8),
       let obj = try? JSONSerialization.jsonObject(with: d) as? [String: Any],
       let txt = obj["text"] as? String {
        return TranscribeResult(ok: true, engine: "qwen3-asr", text: txt.trimmingCharacters(in: .whitespacesAndNewlines), error: "")
    }
    return TranscribeResult(ok: true, engine: "qwen3-asr", text: raw, error: "")
}

func runAppleOfflineASR(wavPath: String, localeId: String) -> TranscribeResult {
    guard let rec = SFSpeechRecognizer(locale: Locale(identifier: localeId)) else {
        return TranscribeResult(ok: false, engine: "apple-speech", text: "", error: "系统不支持语言区域 \(localeId)")
    }
    guard rec.supportsOnDeviceRecognition else {
        return TranscribeResult(ok: false, engine: "apple-speech", text: "", error: "当前 macOS 未启用 \(localeId) 端侧离线语音识别。")
    }
    let req = SFSpeechURLRecognitionRequest(url: URL(fileURLWithPath: wavPath))
    req.requiresOnDeviceRecognition = true
    req.shouldReportPartialResults = false

    let sem = DispatchSemaphore(value: 0)
    var finalText = ""
    var errMsg = ""
    let task = rec.recognitionTask(with: req) { result, error in
        if let r = result, r.isFinal {
            finalText = r.bestTranscription.formattedString
            sem.signal()
        } else if let e = error {
            errMsg = e.localizedDescription
            sem.signal()
        }
    }
    if sem.wait(timeout: .now() + .seconds(30)) == .timedOut {
        task.cancel()
        return TranscribeResult(ok: false, engine: "apple-speech", text: "", error: "系统离线语音识别超时。")
    }
    if !errMsg.isEmpty && finalText.isEmpty {
        return TranscribeResult(ok: false, engine: "apple-speech", text: "", error: errMsg)
    }
    return TranscribeResult(ok: true, engine: "apple-speech", text: finalText, error: "")
}

func transcribeFile(wavPath: String, localeId: String) -> TranscribeResult {
    guard FileManager.default.isReadableFile(atPath: wavPath) else {
        return TranscribeResult(ok: false, engine: "none", text: "", error: "无法读取音频文件：\(wavPath)")
    }
    let qbin = configuredQwenBin()
    let qmodel = defaultQwenModelPath()
    if qwenReady(qbin, qmodel) {
        let r = runQwenASR(bin: qbin, model: qmodel, wavPath: wavPath)
        if r.ok { return r }
    }
    return runAppleOfflineASR(wavPath: wavPath, localeId: localeId)
}

// The desktop owns a private directory for the lifetime of its helper.
// Exclusive creation also protects standalone callers from overwriting a file.
func reserveRecording(in directory: String?) -> (URL, Int32)? {
    let base: URL
    let name: String
    if let directory {
        base = URL(fileURLWithPath: directory, isDirectory: true)
        guard directory.hasPrefix("/"), base.lastPathComponent.hasPrefix("amazme-voice-") else { return nil }
        name = "recording.wav"
    } else {
        base = FileManager.default.temporaryDirectory
        name = "amazme-voice-\(UUID().uuidString).wav"
    }
    let dir = Darwin.open(base.path, O_RDONLY | O_DIRECTORY | O_CLOEXEC | O_NOFOLLOW)
    guard dir >= 0 else { return nil }
    let fd = Darwin.openat(dir, name, O_WRONLY | O_CREAT | O_EXCL | O_NOFOLLOW, 0o600)
    guard fd >= 0 else { Darwin.close(dir); return nil }
    Darwin.close(fd)
    return (base.appendingPathComponent(name), dir)
}

func runRecord(maxSeconds: Int, localeId: String, directory: String?) -> Int32 {
    let clampedMax = max(1, min(maxSeconds, 300))
    let status = AVCaptureDevice.authorizationStatus(for: .audio)
    if status == .denied || status == .restricted {
        emitJSON(FinalFrame(kind: "final", ok: false, engine: "none", text: "", error: "麦克风权限被拒绝，请在系统设置中授权 AmazMe。"))
        return 1
    }
    guard let (wavURL, folder) = reserveRecording(in: directory) else {
        emitJSON(FinalFrame(kind: "final", ok: false, engine: "none", text: "", error: "无法创建录音临时文件。"))
        return 1
    }
    defer {
        _ = Darwin.unlinkat(folder, wavURL.lastPathComponent, 0)
        Darwin.close(folder)
    }

    let engine = AVAudioEngine()
    let inputNode = engine.inputNode
    let hwFormat = inputNode.outputFormat(forBus: 0)
    guard hwFormat.sampleRate > 0,
          let targetFormat = AVAudioFormat(commonFormat: .pcmFormatInt16, sampleRate: 16000, channels: 1, interleaved: true),
          let converter = AVAudioConverter(from: hwFormat, to: targetFormat),
          let outFile = try? AVAudioFile(forWriting: wavURL, settings: targetFormat.settings, commonFormat: .pcmFormatInt16, interleaved: true) else {
        emitJSON(FinalFrame(kind: "final", ok: false, engine: "none", text: "", error: "无法初始化 16 kHz PCM 音频采集通道。"))
        return 1
    }

    var latestRms: Double = 0.0
    let lock = NSLock()
    inputNode.installTap(onBus: 0, bufferSize: 1024, format: hwFormat) { buffer, _ in
        let frameCap = AVAudioFrameCount(Double(buffer.frameLength) * (16000.0 / hwFormat.sampleRate)) + 64
        guard let converted = AVAudioPCMBuffer(pcmFormat: targetFormat, frameCapacity: frameCap) else { return }
        var consumed = false
        var convErr: NSError?
        converter.convert(to: converted, error: &convErr) { _, outStatus in
            if consumed {
                outStatus.pointee = .noDataNow
                return nil
            }
            consumed = true
            outStatus.pointee = .haveData
            return buffer
        }
        if convErr == nil && converted.frameLength > 0 {
            try? outFile.write(from: converted)
            if let ptr = converted.int16ChannelData?[0] {
                var sumSq: Double = 0.0
                let count = Int(converted.frameLength)
                for i in 0..<count {
                    let s = Double(ptr[i]) / 32768.0
                    sumSq += s * s
                }
                let rms = count > 0 ? sqrt(sumSq / Double(count)) : 0.0
                lock.lock()
                latestRms = rms
                lock.unlock()
            }
        }
    }

    do {
        try engine.start()
    } catch {
        emitJSON(FinalFrame(kind: "final", ok: false, engine: "none", text: "", error: "启动录音失败：\(error.localizedDescription)"))
        return 1
    }

    var stopRequested = false
    let stopLock = NSLock()
    DispatchQueue.global(qos: .userInitiated).async {
        while let line = readLine() {
            let trimmed = line.trimmingCharacters(in: .whitespacesAndNewlines)
            if trimmed == "stop" || trimmed == "cancel" {
                stopLock.lock()
                stopRequested = true
                stopLock.unlock()
                break
            }
        }
        stopLock.lock()
        stopRequested = true
        stopLock.unlock()
    }

    let start = Date()
    var lastSec = -1
    while true {
        stopLock.lock()
        let done = stopRequested
        stopLock.unlock()
        let elapsed = Int(Date().timeIntervalSince(start))
        if done || elapsed >= clampedMax { break }
        if elapsed != lastSec {
            lastSec = elapsed
            lock.lock()
            let r = latestRms
            lock.unlock()
            emitJSON(LevelFrame(kind: "level", rms: (r * 1000.0).rounded() / 1000.0, elapsed_s: elapsed))
        }
        Thread.sleep(forTimeInterval: 0.1)
    }

    inputNode.removeTap(onBus: 0)
    engine.stop()

    let res = transcribeFile(wavPath: wavURL.path, localeId: localeId)
    emitJSON(FinalFrame(kind: "final", ok: res.ok, engine: res.engine, text: res.text, error: res.error))
    return res.ok ? 0 : 1
}

// CLI Entrypoint
let args = CommandLine.arguments
let cmd = args.count > 1 ? args[1] : "probe"
var localeId = "zh-CN"
if let idx = args.firstIndex(of: "--locale"), idx + 1 < args.count {
    localeId = args[idx + 1]
}

switch cmd {
case "probe":
    let qbin = configuredQwenBin()
    let qmodel = defaultQwenModelPath()
    let qok = qwenReady(qbin, qmodel)
    let aok = appleSpeechOfflineAvailable(localeId: localeId)
    let pref = qok ? "qwen3-asr" : (aok ? "apple-speech" : "unavailable")
    emitJSON(ProbeResult(
        ok: qok || aok, mic_status: micAuthString(), apple_speech_offline: aok,
        qwen_bin: qbin, qwen_model: qmodel, qwen_ready: qok, preferred_engine: pref
    ))
    exit(0)
case "transcribe-file":
    guard args.count > 2 else {
        emitJSON(TranscribeResult(ok: false, engine: "none", text: "", error: "missing wav path"))
        exit(2)
    }
    let res = transcribeFile(wavPath: args[2], localeId: localeId)
    emitJSON(res)
    exit(res.ok ? 0 : 1)
case "record":
    var maxSec = 300
    if let idx = args.firstIndex(of: "--max-seconds"), idx + 1 < args.count, let v = Int(args[idx + 1]) {
        maxSec = v
    }
    var directory: String?
    if let idx = args.firstIndex(of: "--capture-dir") {
        guard idx + 1 < args.count else { exit(2) }
        directory = args[idx + 1]
    }
    exit(runRecord(maxSeconds: maxSec, localeId: localeId, directory: directory))
default:
    emitJSON(TranscribeResult(ok: false, engine: "none", text: "", error: "unknown command: \(cmd)"))
    exit(2)
}
