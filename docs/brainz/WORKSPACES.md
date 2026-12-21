# Window layouts and presentations

These screenshots use three sample documents in a temporary Studio process.
The panels are part of Brainz. There is no separate window manager to install.

| 1 · Quick Tools → Windows | 2 · Work gear → Edit → Window layout | 3 · Avatar → Present |
| --- | --- | --- |
| ![Three synthetic panes](images/workspaces-layout.png) | ![Saving selected windows](images/workspaces-project.png) | ![Fitting the demo window](images/workspaces-present.png) |
| Drag apps into the panes. Apply the layout. | Choose the windows to remember. Save, then use Resume workspace. | Fit one window or preview a sequence of sources. Start sharing in the meeting app. |

See [controls and permissions](CAPTURE.md#arrange-windows) and
[project scope](DOT_WORK.md#projects). Use **Choose Apps** in macOS
when offered. Choose only the apps you want Brainz to move. An empty list
means no target has been added. Try the action again after granting
access. Ordinary placement does not require screen capture.

## Implementation and checks

The Rust desktop adapter, Quick Tools, layout store and presentation
session live in Brainz. The existing capture helper renders only the
chosen window in multi-window mode. The release and local scripts package
the desktop library. No virtual display, private Space control, browser
automation or external drag interception is included.

The Swift suites cover geometry, swaps, rollback, layout persistence,
matching and invalidating old frame tokens. The isolated AppKit fixture
checked moving a sample document, excluding Quick Tools, reopening with
Undo intact and restoring a centered presentation. The Rust library tests,
Clippy and isolated ad-hoc bundle verification passed on the development Mac.
Some apps impose minimum sizes. Synchronous Accessibility operations have
per-call timeouts and can still delay a command. Verify per-app grants,
full-screen and Stage Manager transitions, physical docking and the audience
view in each conferencing app before relying on them. Use fictional material.
The fixture does not exercise live screen capture, sharing or device routing.

## Design references

All six repositories were studied under their MIT licenses. The implementation
uses original code and existing Brainz assets. No upstream source, artwork,
binary or dependency was incorporated. Existing Brainz notices still apply.

- [Rectangle](https://github.com/rxhanson/Rectangle/tree/1ddb1db4212e8b82cdb76584a38dcede0b9a0e7b) informed command dispatch and usable-area geometry.
- [Rooms](https://github.com/saragordic/rooms/tree/c659cc223f7b54b5a4d71ce859fb98d413af632c) informed one-to-one window matching.
- [DeskPad](https://github.com/Stengo/DeskPad/tree/c3349f0e237e000cb4826fb3ea1cdd1c44949461) inspired the dedicated share target.
- [RectZones](https://github.com/RectZones/RectZones/tree/58ba1b21eb542ac31f7c9b86fbdbb8b6fd33282d) informed zone previews.
- [LayoutLock](https://github.com/Brkgng/LayoutLock/tree/dbf11eb2b7ac8c70a37e0685b14126666c1a4c8d) informed display-relative storage.
- [Sightline](https://github.com/mhersson/sightline/tree/891f9d38a5cee9e6612e56873138fb7c951a12b8) informed rendering a single approved source in a stable output window.
