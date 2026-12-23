import AppIntents
import Foundation

/// Interactive Lock Screen / Dynamic Island AppIntent for 1-tap Approve / Deny
/// on agent approval gates without unlocking or launching the full app.
public struct DecideApprovalIntent: LiveActivityIntent {
    public static var title: LocalizedStringResource = "Decide World Approval"
    public static var description = IntentDescription("Approves or denies a pending World agent approval gate.")

    @Parameter(title: "Approval ID")
    public var approvalId: String

    @Parameter(title: "Approved")
    public var approved: Bool

    @Parameter(title: "Server Base URL")
    public var serverBaseURL: String

    public init() {}

    public init(approvalId: String, approved: Bool, serverBaseURL: String) {
        self.approvalId = approvalId
        self.approved = approved
        self.serverBaseURL = serverBaseURL
    }

    public func perform() async throws -> some IntentResult {
        let resolvedURL: String = {
            let trimmed = serverBaseURL.trimmingCharacters(in: .whitespacesAndNewlines)
            if !trimmed.isEmpty { return trimmed }
            if let activeID = SharedStore.shared.loadActiveServerID(),
               let match = SharedStore.shared.loadServers().first(where: { $0.id == activeID }) {
                return match.baseURL
            }
            return SharedStore.shared.homeServer()?.baseURL ?? ""
        }()
        guard !resolvedURL.isEmpty, !approvalId.isEmpty else {
            return .result()
        }
        let client = WorldAPIClient(baseURL: resolvedURL)
        try? await client.decideApproval(id: approvalId, approved: approved)
        return .result()
    }
}
