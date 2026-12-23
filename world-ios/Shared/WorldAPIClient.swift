import Foundation

public enum WorldAPIError: LocalizedError {
    case invalidURL(String)
    case httpStatus(Int, String)
    case offline(String)

    public var errorDescription: String? {
        switch self {
        case .invalidURL(let s): return "Invalid server URL: \(s)"
        case .httpStatus(let code, let msg): return "Server error (\(code)): \(msg)"
        case .offline(let msg): return msg
        }
    }
}

public struct WorldAPIClient {
    public let baseURL: String
    private let session: URLSession

    private static let sharedSession: URLSession = {
        let cfg = URLSessionConfiguration.default
        cfg.timeoutIntervalForRequest = 12
        cfg.timeoutIntervalForResource = 20
        cfg.waitsForConnectivity = false
        cfg.httpMaximumConnectionsPerHost = 6
        return URLSession(configuration: cfg)
    }()

    public static func isCancellation(_ error: Error) -> Bool {
        if error is CancellationError { return true }
        if let urlError = error as? URLError, urlError.code == .cancelled { return true }
        let ns = error as NSError
        return ns.domain == NSURLErrorDomain && ns.code == NSURLErrorCancelled
    }

    public init(baseURL: String, timeout: TimeInterval = 12) {
        self.baseURL = WorldServer.normalizeURL(baseURL)
        if timeout == 12 {
            self.session = Self.sharedSession
        } else {
            let cfg = URLSessionConfiguration.default
            cfg.timeoutIntervalForRequest = timeout
            cfg.timeoutIntervalForResource = timeout + 8
            cfg.waitsForConnectivity = false
            self.session = URLSession(configuration: cfg)
        }
    }

    private func endpoint(_ path: String) throws -> URL {
        let joined = baseURL + (path.hasPrefix("/") ? path : "/\(path)")
        guard let url = URL(string: joined) else {
            throw WorldAPIError.invalidURL(joined)
        }
        return url
    }

    private func requestData(method: String, path: String, body: Data? = nil) async throws -> Data {
        var req = URLRequest(url: try endpoint(path))
        req.httpMethod = method
        req.setValue("application/json", forHTTPHeaderField: "Accept")
        if let body {
            req.httpBody = body
            req.setValue("application/json", forHTTPHeaderField: "Content-Type")
        }
        let maxAttempts = (method == "GET") ? 2 : 1
        var lastError: Error?
        for attempt in 1...maxAttempts {
            do {
                let (data, resp) = try await session.data(for: req)
                guard let http = resp as? HTTPURLResponse else {
                    throw WorldAPIError.offline("No response from server")
                }
                guard (200..<300).contains(http.statusCode) else {
                    let text = String(data: data, encoding: .utf8) ?? HTTPURLResponse.localizedString(forStatusCode: http.statusCode)
                    throw WorldAPIError.httpStatus(http.statusCode, text)
                }
                return data
            } catch let err as WorldAPIError {
                throw err
            } catch {
                if Self.isCancellation(error) {
                    throw CancellationError()
                }
                lastError = error
                if attempt < maxAttempts {
                    try? await Task.sleep(nanoseconds: 250_000_000)
                    if Task.isCancelled { throw CancellationError() }
                    continue
                }
                throw WorldAPIError.offline(error.localizedDescription)
            }
        }
        throw WorldAPIError.offline(lastError?.localizedDescription ?? "Unable to reach server")
    }

    public func status() async throws -> ServerStatusResponse {
        let data = try await requestData(method: "GET", path: "/status")
        return try JSONDecoder().decode(ServerStatusResponse.self, from: data)
    }

    // MARK: - Displays

    public func listDisplays() async throws -> [DisplayInfo] {
        let data = try await requestData(method: "GET", path: "/displays")
        return try JSONDecoder().decode(DisplaysListResponse.self, from: data).displays
    }

    public func fetchDisplayFrame(displayID: String) async throws -> Data {
        try await requestData(method: "GET", path: "/displays/\(displayID)/frame")
    }

    public func takeoverDisplay(displayID: String) async throws -> DisplayInfo {
        let data = try await requestData(method: "POST", path: "/displays/\(displayID)/takeover", body: Data("{}".utf8))
        return try JSONDecoder().decode(DisplaySingleResponse.self, from: data).display
    }

    public func handbackDisplay(displayID: String) async throws -> DisplayInfo {
        let data = try await requestData(method: "POST", path: "/displays/\(displayID)/handback", body: Data("{}".utf8))
        return try JSONDecoder().decode(DisplaySingleResponse.self, from: data).display
    }

    public func sendDisplayInput(
        displayID: String,
        op: String,
        x: Int? = nil,
        y: Int? = nil,
        text: String? = nil,
        key: String? = nil,
        dy: Int? = nil,
        human: Bool = true
    ) async throws {
        var payload: [String: Any] = ["op": op, "human": human]
        if let x { payload["x"] = x }
        if let y { payload["y"] = y }
        if let text { payload["text"] = text }
        if let key { payload["key"] = key }
        if let dy { payload["dy"] = dy }
        let body = try JSONSerialization.data(withJSONObject: payload)
        _ = try await requestData(method: "POST", path: "/displays/\(displayID)/input", body: body)
    }

    // MARK: - Spaces

    public func listSpaces() async throws -> [WorldSpace] {
        let data = try await requestData(method: "GET", path: "/apps")
        return try JSONDecoder().decode(AppsListResponse.self, from: data).apps
    }

    public func spaceURL(id: String) -> URL? {
        URL(string: "\(baseURL)/apps/\(id)/")
    }

    // MARK: - Widgets

    public func listWidgets() async throws -> [WidgetSpec] {
        let data = try await requestData(method: "GET", path: "/widgets")
        return try JSONDecoder().decode(WidgetsListResponse.self, from: data).widgets
    }

    public func listNotifications() async throws -> [WorldNotification] {
        let data = try await requestData(method: "GET", path: "/notifications")
        return try JSONDecoder().decode(NotificationsListResponse.self, from: data).notifications
    }

    public func triggerWidgetAction(widgetID: String, actionID: String, device: String = "ios") async throws {
        let body = try JSONSerialization.data(withJSONObject: [
            "action_id": actionID,
            "device": device,
        ])
        _ = try await requestData(method: "POST", path: "/widgets/\(widgetID)/action", body: body)
    }

    public func registerPushDevice(token: String, sandbox: Bool, deviceName: String) async throws {
        let body = try JSONSerialization.data(withJSONObject: [
            "token": token,
            "platform": "ios",
            "sandbox": sandbox,
            "device_name": deviceName,
        ])
        _ = try await requestData(method: "POST", path: "/push/devices", body: body)
    }
}
