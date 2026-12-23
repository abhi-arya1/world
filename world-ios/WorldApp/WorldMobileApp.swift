import SwiftUI

@main
struct WorldMobileApp: App {
    @StateObject private var state = AppState()

    var body: some Scene {
        WindowGroup {
            ContentView()
                .environmentObject(state)
                .preferredColorScheme(preferredScheme)
                .onOpenURL { url in
                    state.handleIncomingURL(url)
                }
        }
    }

    private var preferredScheme: ColorScheme? {
        switch state.appearance {
        case .system: return nil
        case .light: return .light
        case .dark: return .dark
        }
    }
}
