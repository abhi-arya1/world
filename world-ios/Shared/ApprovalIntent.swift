import ActivityKit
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

        // Optimistically animate the Lock Screen / Dynamic Island Live Activity
        // immediately on tap so the user gets instant feedback instead of dead buttons.
        let matchingActivities = Activity<WorldActivityAttributes>.activities.filter {
            $0.content.state.approvalId == approvalId
        }
        let resolvedStateFor = { (prev: WorldActivityAttributes.ContentState) -> WorldActivityAttributes.ContentState in
            WorldActivityAttributes.ContentState(
                title: prev.title,
                status: approved ? "Approved ✓" : "Denied",
                progress: prev.progress,
                needsHuman: false,
                displayId: prev.displayId,
                approvalId: nil,
                tone: approved ? "success" : "warning"
            )
        }
        for activity in matchingActivities {
            let next = resolvedStateFor(activity.content.state)
            await activity.update(ActivityContent(state: next, staleDate: nil))
        }

        let client = WorldAPIClient(baseURL: resolvedURL)
        let succeeded = (try? await client.decideApproval(id: approvalId, approved: approved)) != nil

        for activity in matchingActivities {
            if succeeded {
                let finalState = resolvedStateFor(activity.content.state)
                await activity.end(
                    ActivityContent(state: finalState, staleDate: nil),
                    dismissalPolicy: .after(Date().addingTimeInterval(3))
                )
            }
        }
        return .result()
    }
}
