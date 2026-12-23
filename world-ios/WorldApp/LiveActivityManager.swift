import ActivityKit
import Foundation
import UIKit

/// Reconciles server-side `/activities` with iOS ActivityKit Live Activities and
/// binds both push-to-start (iOS 17.2+) and per-activity update tokens to the relay + paired servers.
@MainActor
final class LiveActivityManager: ObservableObject {
    static let shared = LiveActivityManager()

    private var pushToStartTask: Task<Void, Never>?
    private var activityUpdatesTask: Task<Void, Never>?
    private var tokenObservationTasks: [String: Task<Void, Never>] = [:]
    private var latestPushToStartToken: String?

    private init() {}

    /// Starts observing iOS 17.2+ ActivityKit push-to-start token updates.
    /// Safe to call multiple times; subsequent calls re-register any known token with updated servers.
    func startObservingPushToStart(servers: @escaping () -> [WorldServer]) {
        guard #available(iOS 17.2, *) else { return }

        if let existing = latestPushToStartToken {
            let currentServers = servers()
            Task { await registerPushToStart(token: existing, servers: currentServers) }
        }

        if pushToStartTask == nil {
            pushToStartTask = Task { [weak self] in
                for await tokenData in Activity<WorldActivityAttributes>.pushToStartTokenUpdates {
                    guard !Task.isCancelled, let self else { break }
                    let hex = tokenData.map { String(format: "%02x", $0) }.joined()
                    self.latestPushToStartToken = hex
                    let currentServers = servers()
                    await self.registerPushToStart(token: hex, servers: currentServers)
                }
            }
        }

        // Also observe remote push-to-start created Live Activities as soon as the app launches
        // so their per-activity update push tokens are immediately bound to all paired servers.
        if activityUpdatesTask == nil {
            activityUpdatesTask = Task { [weak self] in
                guard let self else { return }
                for existing in Activity<WorldActivityAttributes>.activities {
                    self.observePushTokensAcrossServers(
                        for: existing,
                        activityID: existing.attributes.activityId,
                        servers: servers
                    )
                }
                for await activity in Activity<WorldActivityAttributes>.activityUpdates {
                    guard !Task.isCancelled else { break }
                    self.observePushTokensAcrossServers(
                        for: activity,
                        activityID: activity.attributes.activityId,
                        servers: servers
                    )
                }
            }
        }
    }

    private func registerPushToStart(token: String, servers: [WorldServer]) async {
        let secret = SharedStore.shared.loadOrCreatePushSecret()
        await WorldAPIClient.registerPushSecretOnRelay(token: token, pushSecret: secret)

        #if DEBUG
        let sandbox = true
        #else
        let sandbox = false
        #endif
        let deviceName = UIDevice.current.name

        for server in servers {
            let client = WorldAPIClient(baseURL: server.baseURL)
            try? await client.registerPushToStartToken(
                token: token,
                sandbox: sandbox,
                deviceName: deviceName,
                pushSecret: secret
            )
        }
    }

    /// Reconciles local running Live Activities against `GET /activities` from the active server.
    func syncActivities(_ records: [WorldActivityRecord], server: WorldServer) async {
        let authInfo = ActivityAuthorizationInfo()
        guard authInfo.areActivitiesEnabled else { return }

        let existingActivities = Activity<WorldActivityAttributes>.activities
        var byActivityID: [String: Activity<WorldActivityAttributes>] = [:]
        for act in existingActivities {
            byActivityID[act.attributes.activityId] = act
        }

        let activeRecords = records.filter { $0.isActive }
        let activeIDs = Set(activeRecords.map(\.id))

        for record in activeRecords {
            let content = ActivityContent(state: record.contentState, staleDate: nil)
            if let existing = byActivityID[record.id] {
                if existing.content.state != record.contentState {
                    await existing.update(content)
                }
                observePushTokens(for: existing, activityID: record.id, server: server)
            } else {
                let attrs = WorldActivityAttributes(activityId: record.id, title: record.title)
                if let started = try? Activity<WorldActivityAttributes>.request(
                    attributes: attrs,
                    content: content,
                    pushType: .token
                ) {
                    byActivityID[record.id] = started
                    observePushTokens(for: started, activityID: record.id, server: server)
                }
            }
        }

        // End any running Live Activity that is either explicitly ended or no longer present on the server.
        let endedByID = Dictionary(
            records.filter { !$0.isActive }.map { ($0.id, $0) },
            uniquingKeysWith: { first, _ in first }
        )
        for (actID, activity) in byActivityID where !activeIDs.contains(actID) {
            tokenObservationTasks[actID]?.cancel()
            tokenObservationTasks.removeValue(forKey: actID)
            let finalState = endedByID[actID]?.contentState ?? activity.content.state
            let finalContent = ActivityContent(state: finalState, staleDate: nil)
            await activity.end(finalContent, dismissalPolicy: .after(Date().addingTimeInterval(5)))
        }
    }

    private func observePushTokens(
        for activity: Activity<WorldActivityAttributes>,
        activityID: String,
        server: WorldServer
    ) {
        guard tokenObservationTasks[activityID] == nil else { return }
        let serverURL = server.baseURL
        tokenObservationTasks[activityID] = Task { [weak self] in
            for await tokenData in activity.pushTokenUpdates {
                guard !Task.isCancelled else { break }
                let hex = tokenData.map { String(format: "%02x", $0) }.joined()
                let secret = SharedStore.shared.loadOrCreatePushSecret()
                await WorldAPIClient.registerPushSecretOnRelay(token: hex, pushSecret: secret)

                #if DEBUG
                let sandbox = true
                #else
                let sandbox = false
                #endif
                let deviceName = await MainActor.run { UIDevice.current.name }
                let client = WorldAPIClient(baseURL: serverURL)
                try? await client.registerActivityToken(
                    activityID: activityID,
                    token: hex,
                    sandbox: sandbox,
                    deviceName: deviceName,
                    pushSecret: secret
                )
            }
            await MainActor.run {
                _ = self?.tokenObservationTasks.removeValue(forKey: activityID)
            }
        }
    }

    private func observePushTokensAcrossServers(
        for activity: Activity<WorldActivityAttributes>,
        activityID: String,
        servers: @escaping () -> [WorldServer]
    ) {
        guard tokenObservationTasks[activityID] == nil else { return }
        tokenObservationTasks[activityID] = Task { [weak self] in
            for await tokenData in activity.pushTokenUpdates {
                guard !Task.isCancelled else { break }
                let hex = tokenData.map { String(format: "%02x", $0) }.joined()
                let secret = SharedStore.shared.loadOrCreatePushSecret()
                await WorldAPIClient.registerPushSecretOnRelay(token: hex, pushSecret: secret)

                #if DEBUG
                let sandbox = true
                #else
                let sandbox = false
                #endif
                let deviceName = await MainActor.run { UIDevice.current.name }
                let targets = await MainActor.run { servers() }
                for server in targets {
                    let client = WorldAPIClient(baseURL: server.baseURL)
                    try? await client.registerActivityToken(
                        activityID: activityID,
                        token: hex,
                        sandbox: sandbox,
                        deviceName: deviceName,
                        pushSecret: secret
                    )
                }
            }
            await MainActor.run {
                _ = self?.tokenObservationTasks.removeValue(forKey: activityID)
            }
        }
    }
}
