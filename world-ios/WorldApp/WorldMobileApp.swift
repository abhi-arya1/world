import SwiftUI

@main
struct WorldMobileApp: App {
    @StateObject private var state = AppState()

    var body: some Scene {
        WindowGroup {
            WorldRootContainer()
                .environmentObject(state)
                .preferredColorScheme(state.preferredColorScheme)
                .onOpenURL { url in
                    state.handleIncomingURL(url)
                }
        }
    }
}

private struct WorldRootContainer: View {
    @EnvironmentObject private var state: AppState
    @Environment(\.colorScheme) private var colorScheme

    private var palette: WorldPalette {
        WorldPalette.themed(dark: colorScheme == .dark, preset: state.themePreset)
    }

    var body: some View {
        ContentView()
            .environment(\.worldPalette, palette)
            .tint(palette.accent)
    }
}
