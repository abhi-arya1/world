# world

Give your AI agents access to your Mac and Linux computers.

Run shell commands, move files, click through native apps, and spin up offscreen virtual displays across your own machines — from one CLI.

## Install

```sh
curl -fsSL https://world.abhia.dev/install.sh | sh
world setup
```

`world setup` installs the background service (as a LaunchAgent backed by `/Applications/World.app` on macOS), guides you through Accessibility, Screen Recording, and Full Disk Access permissions, installs the agent skill, and checks that everything works.

## Quick start

```sh
# Run commands or copy files on another computer over Tailscale
world -S mac sh "xcodebuild -scheme MyApp build"
world cp -r mac:~/build/MyApp.app ./MyApp.app

# Give an agent its own offscreen display so it never steals your mouse
DISP=$(world display new --name "verify" --json | jq -r '.display.id')
world -D "$DISP" open "http://127.0.0.1:3000"
world -D "$DISP" do "click 'Sign in'" "fill 'Email' 'test@example.com' --enter" --then ax
world display rm "$DISP"
```

## Commands

Global flags: `-S <host>` (target another machine), `-D <id>` (target a virtual display), `--json`, `-q`/`-v`, `--timeout 30s`.

| Group | Commands |
| --- | --- |
| **Setup & health** | `world setup`, `world permissions`, `world doctor`, `world update`, `world skill`, `world completion <shell>` |
| **Shell, files & clipboard** | `world sh "<cmd>"`, `world fs read \| write \| push [-r] \| pull [-r]`, `world cp [-r]`, `world clipboard [text]` |
| **Screen & UI** | `world status`, `world windows`, `world see`, `world ax`, `world open`, `world focus`, `world do`, `world run` |
| **Virtual displays** | `world display ls \| new \| rm \| open \| frame \| takeover \| handback \| record` |
| **Background service** | `world server start \| stop \| restart \| status \| logs \| install \| uninstall \| tailscale` |
| **Other machines** | `world hosts ls \| add \| rm \| default \| check \| discover [--add]` |

## Connect another computer

On the machine you want to reach:

```sh
world server tailscale on
```

From your main machine:

```sh
world hosts discover --add
world -S <name> sh "uname -a"
```

Connections stay inside your private [Tailscale](https://tailscale.com) network and only accept requests from your own Tailscale account.

## Documentation

Full docs and benchmarks: [world.abhia.dev](https://world.abhia.dev)

## License

MIT
