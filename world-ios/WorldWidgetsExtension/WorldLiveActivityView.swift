import ActivityKit
import AppIntents
import SwiftUI
import WidgetKit

/// Lock Screen banner and Dynamic Island presentation for World agent Live Activities.
struct WorldLiveActivityWidget: Widget {
    var body: some WidgetConfiguration {
        ActivityConfiguration(for: WorldActivityAttributes.self) { context in
            WorldLiveActivityLockScreenView(
                attributes: context.attributes,
                state: context.state
            )
            .widgetURL(URL(string: "world://activity/\(context.attributes.activityId)"))
            .activityBackgroundTint(Color(hex: 0x161618))
            .activitySystemActionForegroundColor(Color.white.opacity(0.92))
        } dynamicIsland: { context in
            let palette = WorldPalette.themed(dark: true, preset: SharedStore.shared.loadThemePreset())
            let dotColor = statusColor(for: context.state, palette: palette)
            let serverURL = resolvedServerBaseURL()

            return DynamicIsland {
                DynamicIslandExpandedRegion(.leading) {
                    HStack(spacing: 6) {
                        WorldStatusDot(color: dotColor, size: 8)
                        Image(systemName: context.state.needsHuman ? "hand.raised.fill" : "sparkles")
                            .font(.system(size: 12, weight: .semibold))
                            .foregroundStyle(dotColor)
                    }
                    .padding(.leading, 4)
                }

                DynamicIslandExpandedRegion(.trailing) {
                    Group {
                        if context.state.needsHuman {
                            Text("Action")
                                .font(.system(size: 11, weight: .semibold))
                                .foregroundStyle(Color(hex: 0x121214))
                                .padding(.horizontal, 8)
                                .padding(.vertical, 3)
                                .background(palette.pending, in: Capsule())
                        } else if let progress = context.state.progress {
                            Text("\(Int((min(max(progress, 0), 1) * 100).rounded()))%")
                                .font(.system(size: 12, weight: .semibold, design: .monospaced))
                                .foregroundStyle(palette.ink)
                                .contentTransition(.numericText())
                        }
                    }
                    .padding(.trailing, 6)
                }

                DynamicIslandExpandedRegion(.center) {
                    Text(displayTitle(attributes: context.attributes, state: context.state))
                        .font(.system(size: 14, weight: .semibold))
                        .foregroundStyle(palette.ink)
                        .lineLimit(1)
                        .minimumScaleFactor(0.85)
                }

                DynamicIslandExpandedRegion(.bottom) {
                    VStack(alignment: .leading, spacing: 8) {
                        if !context.state.status.isEmpty {
                            Text(context.state.status)
                                .font(.system(size: 12.5))
                                .foregroundStyle(palette.inkSecondary)
                                .lineLimit(2)
                                .contentTransition(.opacity)
                        }

                        if let progress = context.state.progress {
                            ProgressView(value: min(max(progress, 0), 1))
                                .progressViewStyle(.linear)
                                .tint(dotColor)
                        }

                        if let approvalId = context.state.approvalId, !approvalId.isEmpty {
                            HStack(spacing: 8) {
                                Button(intent: DecideApprovalIntent(
                                    approvalId: approvalId,
                                    approved: true,
                                    serverBaseURL: serverURL
                                )) {
                                    Label("Approve", systemImage: "checkmark")
                                        .font(.system(size: 12, weight: .semibold))
                                        .foregroundStyle(palette.primaryInk)
                                        .frame(maxWidth: .infinity)
                                        .padding(.vertical, 7)
                                        .background(palette.primaryBg, in: Capsule())
                                }
                                .buttonStyle(.plain)

                                Button(intent: DecideApprovalIntent(
                                    approvalId: approvalId,
                                    approved: false,
                                    serverBaseURL: serverURL
                                )) {
                                    Label("Deny", systemImage: "xmark")
                                        .font(.system(size: 12, weight: .semibold))
                                        .foregroundStyle(palette.ink)
                                        .frame(maxWidth: .infinity)
                                        .padding(.vertical, 7)
                                        .background(Color.white.opacity(0.10), in: Capsule())
                                }
                                .buttonStyle(.plain)
                            }
                            .transition(.opacity.combined(with: .scale(scale: 0.96)))
                        }
                    }
                    .padding(.horizontal, 8)
                    .padding(.top, 2)
                    .padding(.bottom, 4)
                }
            } compactLeading: {
                WorldStatusDot(color: dotColor, size: 8)
                    .padding(.leading, 4)
            } compactTrailing: {
                if context.state.needsHuman {
                    Text("!")
                        .font(.system(size: 12, weight: .bold))
                        .foregroundStyle(palette.pending)
                        .padding(.trailing, 4)
                } else if let progress = context.state.progress {
                    Text("\(Int((min(max(progress, 0), 1) * 100).rounded()))%")
                        .font(.system(size: 11, weight: .semibold, design: .monospaced))
                        .foregroundStyle(palette.ink)
                        .padding(.trailing, 2)
                } else {
                    Image(systemName: "sparkles")
                        .font(.system(size: 11, weight: .medium))
                        .foregroundStyle(palette.inkSecondary)
                        .padding(.trailing, 2)
                }
            } minimal: {
                if context.state.needsHuman {
                    Image(systemName: "exclamationmark")
                        .font(.system(size: 11, weight: .bold))
                        .foregroundStyle(palette.pending)
                } else {
                    WorldStatusDot(color: dotColor, size: 8)
                }
            }
            .widgetURL(URL(string: "world://activity/\(context.attributes.activityId)"))
            .keylineTint(dotColor)
        }
    }
}

private struct WorldLiveActivityLockScreenView: View {
    let attributes: WorldActivityAttributes
    let state: WorldActivityAttributes.ContentState

    var body: some View {
        let palette = WorldPalette.themed(dark: true, preset: SharedStore.shared.loadThemePreset())
        let dotColor = statusColor(for: state, palette: palette)
        let serverURL = resolvedServerBaseURL()

        VStack(alignment: .leading, spacing: 10) {
            HStack(alignment: .center, spacing: 8) {
                WorldStatusDot(color: dotColor, size: 8)

                Text(displayTitle(attributes: attributes, state: state))
                    .font(.system(size: 15, weight: .semibold))
                    .tracking(-0.2)
                    .foregroundStyle(palette.ink)
                    .lineLimit(1)

                Spacer(minLength: 6)

                if state.needsHuman {
                    HStack(spacing: 4) {
                        Image(systemName: "hand.raised.fill")
                            .font(.system(size: 10, weight: .semibold))
                        Text("Needs you")
                            .font(.system(size: 11, weight: .semibold))
                    }
                    .foregroundStyle(Color(hex: 0x121214))
                    .padding(.horizontal, 8)
                    .padding(.vertical, 3)
                    .background(palette.pending, in: Capsule())
                } else if let progress = state.progress {
                    Text("\(Int((min(max(progress, 0), 1) * 100).rounded()))%")
                        .font(.system(size: 12, weight: .semibold, design: .monospaced))
                        .foregroundStyle(palette.inkSecondary)
                        .contentTransition(.numericText())
                }
            }

            if !state.status.isEmpty {
                Text(state.status)
                    .font(.system(size: 13))
                    .foregroundStyle(palette.inkSecondary)
                    .lineLimit(2)
                    .fixedSize(horizontal: false, vertical: true)
                    .contentTransition(.opacity)
            }

            if let progress = state.progress {
                ProgressView(value: min(max(progress, 0), 1))
                    .progressViewStyle(.linear)
                    .tint(dotColor)
            }

            if let approvalId = state.approvalId, !approvalId.isEmpty {
                HStack(spacing: 8) {
                    Button(intent: DecideApprovalIntent(
                        approvalId: approvalId,
                        approved: true,
                        serverBaseURL: serverURL
                    )) {
                        Label("Approve", systemImage: "checkmark")
                            .font(.system(size: 13, weight: .semibold))
                            .foregroundStyle(palette.primaryInk)
                            .frame(maxWidth: .infinity)
                            .padding(.vertical, 8)
                            .background(palette.primaryBg, in: Capsule())
                    }
                    .buttonStyle(.plain)

                    Button(intent: DecideApprovalIntent(
                        approvalId: approvalId,
                        approved: false,
                        serverBaseURL: serverURL
                    )) {
                        Label("Deny", systemImage: "xmark")
                            .font(.system(size: 13, weight: .semibold))
                            .foregroundStyle(palette.ink)
                            .frame(maxWidth: .infinity)
                            .padding(.vertical, 8)
                            .background(Color.white.opacity(0.09), in: Capsule())
                            .overlay {
                                Capsule().strokeBorder(palette.rimTop, lineWidth: 0.75)
                            }
                    }
                    .buttonStyle(.plain)
                }
                .padding(.top, 2)
                .transition(.opacity.combined(with: .scale(scale: 0.96)))
            }
        }
        .padding(.horizontal, 18)
        .padding(.vertical, 16)
        .animation(.smooth(duration: 0.25), value: state)
    }
}

private func displayTitle(
    attributes: WorldActivityAttributes,
    state: WorldActivityAttributes.ContentState
) -> String {
    let trimmed = state.title.trimmingCharacters(in: .whitespacesAndNewlines)
    return trimmed.isEmpty ? attributes.title : trimmed
}

private func statusColor(
    for state: WorldActivityAttributes.ContentState,
    palette: WorldPalette
) -> Color {
    if state.needsHuman { return palette.pending }
    if let tone = state.tone, !tone.isEmpty {
        return palette.widgetTone(tone, fallback: palette.live)
    }
    return palette.live
}

private func resolvedServerBaseURL() -> String {
    if let activeID = SharedStore.shared.loadActiveServerID(),
       let match = SharedStore.shared.loadServers().first(where: { $0.id == activeID }) {
        return match.baseURL
    }
    return SharedStore.shared.homeServer()?.baseURL ?? ""
}
