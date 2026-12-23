import SwiftUI

@main
struct WorldMobileApp: App {
    @StateObject private var state = AppState()

    var body: some Scene {
        WindowGroup {
            ContentView()
                .environmentObject(state)
                .preferredColorScheme(state.preferredColorScheme)
                .onOpenURL { url in
                    state.handleIncomingURL(url)
                }
        }
    }
}
