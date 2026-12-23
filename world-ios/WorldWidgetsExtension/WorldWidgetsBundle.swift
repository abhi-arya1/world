import SwiftUI
import WidgetKit

@main
struct WorldWidgetsBundle: WidgetBundle {
    var body: some Widget {
        WorldDynamicWidget()
        WorldLiveActivityWidget()
    }
}
