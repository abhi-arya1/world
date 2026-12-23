# Isolated Displays & Live Takeover

Isolated Displays let your AI agents work on their own private virtual screen so they never steal your mouse, interrupt your typing, or cover your windows.

- On **macOS**, World creates a native virtual display.
- On **Linux**, World creates an isolated virtual X11 display automatically.

## Create and use a display

```bash
# Create a new 1280x800 display
world displays create --name "Browser" --width 1280 --height 800

# Open a URL or app inside that display
world displays open <display-id> https://example.com

# Take a screenshot of just that display
world displays see <display-id> -o frame.jpg

# List running displays
world displays list
```

## Send clicks and typing to a display

```bash
world displays input <display-id> click --x 420 --y 260
world displays input <display-id> type --text "hello world"
world displays input <display-id> key --key Return
```

## Live Takeover & Hand Back

Sometimes an agent hits a login screen, 2FA prompt, or CAPTCHA that you should handle yourself.

### From World.app
1. Open **Displays** in the sidebar to see every running agent display live.
2. Click **Float** to pop the display out into a compact picture-in-picture window that stays on top while you work.
3. Click **Take Over** — the border turns amber, agent input is automatically paused, and your clicks and keystrokes go straight into the display.
4. Click **Hand Back** when you're done — the agent immediately resumes right where it left off.

### From the CLI

```bash
# Pause the agent and take control
world displays takeover <display-id>

# Give control back to the agent
world displays handback <display-id>

# Close and clean up the display
world displays destroy <display-id>
```

While you have control, any agent input attempt receives a clear `423 Locked` response ("human takeover active") so the agent knows to wait instead of fighting you for the cursor.
