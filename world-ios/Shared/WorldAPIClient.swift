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

    // MARK: - Push Relay & Registration

    public static let pushRelayRegisterURL = "https://world.abhia.dev/push/register"

    /// Binds a per-device push_secret to an APNs / ActivityKit token on the stateless relay.
    /// Best-effort: treats 401 `secret_already_bound` and transient errors as non-fatal.
    public static func registerPushSecretOnRelay(token: String, pushSecret: String) async {
        guard let url = URL(string: pushRelayRegisterURL) else { return }
        var req = URLRequest(url: url)
        req.httpMethod = "POST"
        req.setValue("application/json", forHTTPHeaderField: "Content-Type")
        req.setValue("application/json", forHTTPHeaderField: "Accept")
        req.setValue(pushSecret, forHTTPHeaderField: "X-World-Push-Secret")
        let payload: [String: Any] = [
            "token": token,
            "push_secret": pushSecret,
        ]
        guard let body = try? JSONSerialization.data(withJSONObject: payload) else { return }
        req.httpBody = body
        do {
            let (_, resp) = try await sharedSession.data(for: req)
            if let http = resp as? HTTPURLResponse, http.statusCode == 401 {
                // Token already bound to a secret on the relay; nothing more to do.
                return
            }
        } catch {
            // Best-effort relay binding; server registration proceeds regardless.
        }
    }

    public func registerPushDevice(
        token: String,
        sandbox: Bool,
        deviceName: String,
        pushSecret: String? = nil
    ) async throws {
        var payload: [String: Any] = [
            "token": token,
            "platform": "ios",
            "sandbox": sandbox,
            "device_name": deviceName,
        ]
        if let pushSecret, !pushSecret.isEmpty {
            payload["push_secret"] = pushSecret
        }
        let body = try JSONSerialization.data(withJSONObject: payload)
        _ = try await requestData(method: "POST", path: "/push/devices", body: body)
    }

    // MARK: - Live Activities & Approvals

    public func listActivities() async throws -> [WorldActivityRecord] {
        let data = try await requestData(method: "GET", path: "/activities")
        return try JSONDecoder().decode(ActivitiesListResponse.self, from: data).activities
    }

    public func registerActivityToken(
        activityID: String,
        token: String,
        sandbox: Bool,
        deviceName: String,
        pushSecret: String
    ) async throws {
        let body = try JSONSerialization.data(withJSONObject: [
            "token": token,
            "environment": sandbox ? "sandbox" : "production",
            "device_name": deviceName,
            "push_secret": pushSecret,
        ])
        _ = try await requestData(method: "POST", path: "/activities/\(activityID)/token", body: body)
    }

    public func registerPushToStartToken(
        token: String,
        sandbox: Bool,
        deviceName: String,
        pushSecret: String
    ) async throws {
        let body = try JSONSerialization.data(withJSONObject: [
            "token": token,
            "environment": sandbox ? "sandbox" : "production",
            "device_name": deviceName,
            "push_secret": pushSecret,
        ])
        _ = try await requestData(method: "POST", path: "/activities/push-to-start-token", body: body)
    }

    public func decideApproval(id: String, approved: Bool, decidedBy: String = "ios-live-activity") async throws {
        let action = approved ? "approve" : "deny"
        let body = try JSONSerialization.data(withJSONObject: [
            "approved": approved,
            "decided_by": decidedBy,
            "note": decidedBy,
        ])
        do {
            _ = try await requestData(method: "POST", path: "/approvals/\(id)/\(action)", body: body)
        } catch WorldAPIError.httpStatus(404, _) {
            _ = try await requestData(method: "POST", path: "/approvals/\(id)/decide", body: body)
        }
    }
}
