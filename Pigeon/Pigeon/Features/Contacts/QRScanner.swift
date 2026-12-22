import AVFoundation
import SwiftUI
import UIKit

/// Decides which frames of a held-up code count as a scan. The camera reports
/// a code many times a second; one still in view was already handled.
struct ScanGate {
  static let rescanInterval: Duration = .seconds(2)

  private var last: (value: String, seen: ContinuousClock.Instant)?

  mutating func admits(_ value: String, at now: ContinuousClock.Instant) -> Bool {
    defer { last = (value, now) }
    guard let last, last.value == value else { return true }
    return now - last.seen >= Self.rescanInterval
  }
}

/// A live camera that reports each QR code it sees, or says why it can't.
struct QRScanner: View {
  let onScan: (String) -> Void

  @Environment(\.openURL) private var openURL
  @State private var access = AVCaptureDevice.authorizationStatus(for: .video)

  var body: some View {
    switch access {
    case .authorized where AVCaptureDevice.default(for: .video) != nil:
      ZStack {
        ScannerPreview(onScan: onScan)
        ScannerReticle()
      }
    case .authorized:
      notice("No camera available")
    case .notDetermined:
      Color.black.task {
        access = await AVCaptureDevice.requestAccess(for: .video) ? .authorized : .denied
      }
    default:
      notice("Pigeon can't use the camera") {
        Button("Open Settings") {
          if let settings = URL(string: UIApplication.openSettingsURLString) { openURL(settings) }
        }
        .buttonStyle(.bordered)
      }
    }
  }

  private func notice(_ text: String) -> some View {
    notice(text) { EmptyView() }
  }

  private func notice(_ text: String, @ViewBuilder action: () -> some View) -> some View {
    VStack(spacing: 14) {
      Image(systemName: "camera.fill").font(.largeTitle)
      Text(text).font(.headline)
      action()
    }
    .foregroundStyle(.white)
    .tint(.white)
    .frame(maxWidth: .infinity, maxHeight: .infinity)
    .background(.black)
  }
}

private struct ScannerPreview: UIViewControllerRepresentable {
  let onScan: (String) -> Void

  func makeCoordinator() -> Coordinator { Coordinator(onScan: onScan) }

  func makeUIViewController(context: Context) -> ScannerViewController {
    let controller = ScannerViewController()
    controller.coordinator = context.coordinator
    return controller
  }

  func updateUIViewController(_: ScannerViewController, context _: Context) {}

  final class Coordinator: NSObject, AVCaptureMetadataOutputObjectsDelegate {
    private let onScan: (String) -> Void
    private var gate = ScanGate()

    init(onScan: @escaping (String) -> Void) { self.onScan = onScan }

    func metadataOutput(
      _: AVCaptureMetadataOutput,
      didOutput metadataObjects: [AVMetadataObject],
      from _: AVCaptureConnection
    ) {
      guard let object = metadataObjects.first as? AVMetadataMachineReadableCodeObject,
        object.type == .qr, let value = object.stringValue,
        gate.admits(value, at: .now)
      else { return }
      onScan(value)
    }
  }
}

private final class ScannerViewController: UIViewController {
  weak var coordinator: ScannerPreview.Coordinator?
  private let session = AVCaptureSession()
  private var previewLayer: AVCaptureVideoPreviewLayer?

  override func viewDidLoad() {
    super.viewDidLoad()
    view.backgroundColor = .black
    configureSession()
  }

  private func configureSession() {
    guard let device = AVCaptureDevice.default(for: .video),
      let input = try? AVCaptureDeviceInput(device: device),
      session.canAddInput(input)
    else { return }
    session.addInput(input)

    let output = AVCaptureMetadataOutput()
    guard session.canAddOutput(output) else { return }
    session.addOutput(output)
    output.setMetadataObjectsDelegate(coordinator, queue: .main)
    output.metadataObjectTypes = [.qr]

    let preview = AVCaptureVideoPreviewLayer(session: session)
    preview.videoGravity = .resizeAspectFill
    preview.frame = view.layer.bounds
    view.layer.addSublayer(preview)
    previewLayer = preview

    Task.detached { [session] in session.startRunning() }
  }

  override func viewDidLayoutSubviews() {
    super.viewDidLayoutSubviews()
    previewLayer?.frame = view.layer.bounds
  }

  override func viewWillDisappear(_ animated: Bool) {
    super.viewWillDisappear(animated)
    if session.isRunning { session.stopRunning() }
  }
}
