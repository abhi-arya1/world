import ActivityKit
import Foundation

/// ActivityKit attributes for live agent runs on the Lock Screen and Dynamic Island.
/// Field names and JSON coding keys match `src/activities.rs` (`build_live_activity_payload`)
/// 1:1 so remote ActivityKit APNs pushes (including iOS 17.2+ push-to-start) decode cleanly.
public struct WorldActivityAttributes: ActivityAttributes {
    public struct ContentState: Codable, Hashable {
        public var title: String
        public var status: String
        public var progress: Double?
        public var needsHuman: Bool
        public var displayId: String?
        public var approvalId: String?
        public var tone: String?

        enum CodingKeys: String, CodingKey {
            case title
            case status
            case progress
            case needsHuman = "needs_human"
            case displayId = "display_id"
            case approvalId = "approval_id"
            case tone
        }

        public init(
            title: String,
            status: String,
            progress: Double? = nil,
            needsHuman: Bool = false,
            displayId: String? = nil,
            approvalId: String? = nil,
            tone: String? = nil
        ) {
            self.title = title
            self.status = status
            self.progress = progress
            self.needsHuman = needsHuman
            self.displayId = displayId
            self.approvalId = approvalId
            self.tone = tone
        }

        public init(from decoder: Decoder) throws {
            let c = try decoder.container(keyedBy: CodingKeys.self)
            self.title = try c.decodeIfPresent(String.self, forKey: .title) ?? ""
            self.status = try c.decodeIfPresent(String.self, forKey: .status) ?? ""
            self.progress = try c.decodeIfPresent(Double.self, forKey: .progress)
            self.needsHuman = try c.decodeIfPresent(Bool.self, forKey: .needsHuman) ?? false
            self.displayId = try c.decodeIfPresent(String.self, forKey: .displayId)
            self.approvalId = try c.decodeIfPresent(String.self, forKey: .approvalId)
            self.tone = try c.decodeIfPresent(String.self, forKey: .tone)
        }
    }

    public var activityId: String
    public var title: String

    enum CodingKeys: String, CodingKey {
        case activityId = "activity_id"
        case title
    }

    public init(activityId: String, title: String) {
        self.activityId = activityId
        self.title = title
    }
}

/// Server-side Live Activity record returned by `GET /activities`.
public struct WorldActivityRecord: Identifiable, Codable, Equatable {
    public let id: String
    public let title: String
    public let status: String
    public let progress: Double?
    public let displayId: String?
    public let approvalId: String?
    public let needsHuman: Bool
    public let tone: String?
    public let state: String
    public let createdAtMs: UInt64
    public let updatedAtMs: UInt64

    enum CodingKeys: String, CodingKey {
        case id, title, status, progress, tone, state
        case displayId = "display_id"
        case approvalId = "approval_id"
        case needsHuman = "needs_human"
        case createdAtMs = "created_at_ms"
        case updatedAtMs = "updated_at_ms"
    }

    public var isActive: Bool {
        state.lowercased() == "active"
    }

    public var contentState: WorldActivityAttributes.ContentState {
        WorldActivityAttributes.ContentState(
            title: title,
            status: status,
            progress: progress,
            needsHuman: needsHuman,
            displayId: displayId,
            approvalId: approvalId,
            tone: tone
        )
    }
}

public struct ActivitiesListResponse: Codable {
    public let ok: Bool
    public let activities: [WorldActivityRecord]
}
