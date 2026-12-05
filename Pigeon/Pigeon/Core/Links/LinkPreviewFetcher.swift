import Foundation
import PigeonFFI

/// Builds a link preview on the sender's phone (ADR 0011). The fetch is
/// bounded and anonymous: an ephemeral session with no cookies, cache, or
/// stored credentials, at most `maximumRedirects` redirects to public http(s)
/// hosts, `maximumBytes` of HTML, and `timeout` seconds in all. It never runs
/// for a received message.
///
/// LinkPresentation's `LPMetadataProvider` is not used because it cannot turn
/// off cookies or bound the bytes and redirects it follows.
struct LinkPreviewFetcher: Sendable {
  static let timeout: TimeInterval = 8
  static let maximumBytes = 512 * 1_024
  static let maximumRedirects = 3

  private let session: URLSession
  /// The host of every preview fetch this process started. Tests use it to
  /// show that receiving a link never fetches it.
  static let startedHosts = StartedHosts()

  init() {
    let configuration = URLSessionConfiguration.ephemeral
    configuration.httpCookieAcceptPolicy = .never
    configuration.httpShouldSetCookies = false
    configuration.httpCookieStorage = nil
    configuration.urlCredentialStorage = nil
    configuration.urlCache = nil
    configuration.requestCachePolicy = .reloadIgnoringLocalAndRemoteCacheData
    configuration.timeoutIntervalForRequest = Self.timeout
    configuration.timeoutIntervalForResource = Self.timeout
    configuration.httpAdditionalHeaders = ["Accept": "text/html"]
    session = URLSession(configuration: configuration)
  }

  /// The preview for `link`, written as the message text shows it, or nil
  /// when the page has nothing to show or the fetch broke a bound.
  func preview(for link: String) async -> PigeonLinkPreview? {
    guard let url = URL(string: link), LinkHost.isFetchable(url) else { return nil }
    Self.startedHosts.record(url.host() ?? "")
    var request = URLRequest(url: url, timeoutInterval: Self.timeout)
    request.httpShouldHandleCookies = false
    do {
      let (bytes, response) = try await session.bytes(for: request, delegate: RedirectGuard())
      guard let http = response as? HTTPURLResponse, (200..<300).contains(http.statusCode),
        http.mimeType?.lowercased() == "text/html"
      else { return nil }
      var html = Data()
      for try await byte in bytes {
        html.append(byte)
        if html.count >= Self.maximumBytes { break }
      }
      let metadata = LinkPreviewMetadata(
        html: Self.decode(html, encodingName: http.textEncodingName))
      guard !metadata.isEmpty else { return nil }
      return PigeonLinkPreview(
        url: link, title: metadata.title,
        siteName: metadata.siteName.isEmpty ? LinkHost.display(url).host : metadata.siteName,
        description: metadata.description, imageAttachmentIndex: nil)
    } catch {
      return nil
    }
  }

  /// Decodes in the declared charset, or UTF-8. The read may have stopped
  /// inside a multi-byte character, so up to three trailing bytes are dropped.
  private static func decode(_ data: Data, encodingName: String?) -> String {
    var encoding = String.Encoding.utf8
    if let encodingName {
      let cfEncoding = CFStringConvertIANACharSetNameToEncoding(encodingName as CFString)
      if cfEncoding != kCFStringEncodingInvalidId {
        encoding = String.Encoding(rawValue: CFStringConvertEncodingToNSStringEncoding(cfEncoding))
      }
    }
    for trailing in 0...3 {
      if let text = String(bytes: data.dropLast(trailing), encoding: encoding) { return text }
    }
    return ""
  }
}

final class StartedHosts: @unchecked Sendable {
  private let lock = NSLock()
  private var hosts: [String] = []

  func record(_ host: String) { lock.withLock { hosts.append(host) } }
  var all: [String] { lock.withLock { hosts } }
}

/// Follows at most `LinkPreviewFetcher.maximumRedirects` redirects, each to
/// a host the fetcher would fetch directly.
private final class RedirectGuard: NSObject, URLSessionTaskDelegate, @unchecked Sendable {
  private let lock = NSLock()
  private var followed = 0

  func urlSession(
    _: URLSession, task _: URLSessionTask,
    willPerformHTTPRedirection _: HTTPURLResponse, newRequest request: URLRequest,
    completionHandler: @escaping @Sendable (URLRequest?) -> Void
  ) {
    let allowed = lock.withLock {
      followed += 1
      return followed <= LinkPreviewFetcher.maximumRedirects
    }
    guard allowed, LinkHost.isFetchable(request.url) else {
      completionHandler(nil)
      return
    }
    var next = request
    next.httpShouldHandleCookies = false
    completionHandler(next)
  }
}
