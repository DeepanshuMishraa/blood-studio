# Blood Studio

Blood Studio is an open-source alternative to [Screen Studio](https://www.screen.studio/) for all operating systems, written in [Blood](https://github.com/anomalyco/blood).

Record your screen, turn clicks into camera moves, and frame your work in a phone or laptop mockup.

The first targets are macOS, Windows, and Linux. There’s no installable release yet.

## Build and run

The Blood workspace builds the desktop app and a separate capture helper. Use the version in [workspace.blood](workspace.blood) and keep both executables in the same folder. See the [desktop setup](blood/app/README.md) for Linux dependencies and macOS packaging, or the [Windows build](scripts/windows.md).

## Capture and edit

- Click **Capture** to choose a still, recording or web page. On macOS, the iPhone tab also accepts a connected device.
- In the preview card, click the image to edit, pin it to keep it on screen, or copy it to the clipboard. The library stores both the source media and the editable project.
- Use the upload icon to import an image or video. Press **Ctrl+K** on Linux and Windows or **⌘K** on macOS to search by name.
- Click a panel icon to expand its inspector. Click it again to fold the inspector away. Space toggles playback, C splits a recording and the Export menu includes clipboard delivery. Change the bindings in Settings.
- In **Agents**, copy the active server URL or a client configuration. See [local automation](docs/mcp.md) for available tools and how to disable the server.

### Recording privacy

X11 capture includes visible windows in the recorded area, including recording controls. On Linux and Windows, showing the prompter requires an explicit choice each time you open the bar. Keep overlays outside the captured area when you need a clean recording.
