import AppIntents
import Foundation
import WidgetKit

/// Interactive AppIntent executed directly from iOS 17+ WidgetKit buttons.
public struct TriggerWorldWidgetActionIntent: AppIntent {
    public static var title: LocalizedStringResource = "Run World Widget Action"
    public static var description = IntentDescription("Sends a 1-tap widget action to your paired World server.")

    @Parameter(title: "Server URL")
    public var serverURL: String

    @Parameter(title: "Widget ID")
    public var widgetID: String

    @Parameter(title: "Action ID")
    public var actionID: String

    public init() {}

    public init(serverURL: String, widgetID: String, actionID: String) {
        self.serverURL = serverURL
        self.widgetID = widgetID
        self.actionID = actionID
    }

    public func perform() async throws -> some IntentResult {
        let client = WorldAPIClient(baseURL: serverURL)
        try? await client.triggerWidgetAction(widgetID: widgetID, actionID: actionID, device: "ios-widget")
        WidgetCenter.shared.reloadAllTimelines()
        return .result()
    }
}
