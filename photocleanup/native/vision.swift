// On-device Apple Vision helper. Reads image paths, writes one JSON object per line.
// Never writes to the photo files. Compile with: swiftc -O -o vision-helper vision.swift
import AppKit
import Foundation
import Vision

struct Label: Codable {
    var name: String
    var confidence: Float
}

struct Result: Codable {
    var path: String
    var labels: [Label]
    var ocr: String
    var error: String?
}

func loadImage(_ path: String) -> CGImage? {
    let url = URL(fileURLWithPath: path)
    guard let src = CGImageSourceCreateWithURL(url as CFURL, nil) else { return nil }
    let opts: [CFString: Any] = [
        kCGImageSourceCreateThumbnailFromImageAlways: true,
        kCGImageSourceCreateThumbnailWithTransform: true,
        kCGImageSourceThumbnailMaxPixelSize: 2048,
        kCGImageSourceShouldCacheImmediately: true,
    ]
    if let thumb = CGImageSourceCreateThumbnailAtIndex(src, 0, opts as CFDictionary) {
        return thumb
    }
    return CGImageSourceCreateImageAtIndex(src, 0, nil)
}

func classify(_ image: CGImage) throws -> [Label] {
    let request = VNClassifyImageRequest()
    let handler = VNImageRequestHandler(cgImage: image, options: [:])
    try handler.perform([request])
    let observations = (request.results ?? [])
        .filter { $0.confidence >= 0.1 }
        .sorted { $0.confidence > $1.confidence }
        .prefix(15)
    return observations.map { Label(name: $0.identifier, confidence: $0.confidence) }
}

func recognize(_ image: CGImage) throws -> String {
    let request = VNRecognizeTextRequest()
    request.recognitionLevel = .accurate
    request.usesLanguageCorrection = true
    let handler = VNImageRequestHandler(cgImage: image, options: [:])
    try handler.perform([request])
    let lines = (request.results ?? []).compactMap { $0.topCandidates(1).first?.string }
    return lines.joined(separator: "\n")
}

func analyze(_ path: String) -> Result {
    guard let image = loadImage(path) else {
        return Result(path: path, labels: [], ocr: "", error: "could not read image")
    }
    do {
        let labels = try classify(image)
        let ocr = try recognize(image)
        return Result(path: path, labels: labels, ocr: ocr, error: nil)
    } catch {
        return Result(path: path, labels: [], ocr: "", error: String(describing: error))
    }
}

func emit(_ result: Result) {
    let encoder = JSONEncoder()
    encoder.outputFormatting = []
    if let data = try? encoder.encode(result), let line = String(data: data, encoding: .utf8) {
        print(line)
        fflush(stdout)
    }
}

let args = Array(CommandLine.arguments.dropFirst())
if args.isEmpty {
    while let line = readLine() {
        let path = line.trimmingCharacters(in: .whitespacesAndNewlines)
        if path.isEmpty { continue }
        emit(analyze(path))
    }
} else {
    for path in args {
        emit(analyze(path))
    }
}
