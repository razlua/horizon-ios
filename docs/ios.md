# Horizon on iOS (unofficial, experimental)

An unofficial build of the game for iPhone and iPad, sideloaded: there is no App Store or
TestFlight build, and upstream lists iOS as a long-term goal only (docs/upstream/ROADMAP.md,
"Android, iOS and the browser"). This port's own plans are in ROADMAP.md. It is the game alone. The launcher has no iOS counterpart: iOS lets an app neither
download and start another program nor compile native mods.

## What is in the build

`.github/workflows/ios.yml` builds `horizon-client` for `aarch64-apple-ios` on a macOS runner and
wraps it in `Horizon.app` (`packaging/ios/package.sh`, `packaging/ios/Info.plist`). The artifact
is `Horizon-unsigned.ipa`. It holds no Minecraft file.

## Your own resources

The game needs the resources the launcher prepared from your copy of Minecraft (the folder with
`horizon-resources.json`). Preparing runs Mojang's jar on a JVM, which iOS does not have, so it
is done on a computer:

```sh
python tools/ios/add-resources.py Horizon-unsigned.ipa <resources folder> Horizon.ipa
```

That adds them to the app as one `resources.zip`; the game unpacks it into the app's Documents
(`resources/`) at its first start, which takes a while. Without it, copy the folder to
"On My iPhone > Ferrite > resources" with the Files app. The .ipa with your resources in it is
for your own device only.

## Installing

Sign and install `Horizon.ipa` with a sideloading tool (Sideloadly, AltStore, SideStore) and your
own Apple ID. A free Apple ID signs for 7 days at a time.

## Signing in

Every start opens a screen of its own (`game/ios_boot.rs`, `ios_screen.rs`). With no launcher
to hand the game a session, the app signs in itself (`game/ios_account.rs`): a Microsoft device
code with Cazza Launcher's Azure app (`967c7b5b-8b53-4975-b4e3-7c9a394ed3af`, personal accounts,
public client), then Xbox Live, XSTS and the Minecraft services. "Open sign-in page" opens Safari
with the code filled in; "Play offline" skips the sign-in. The first start signs in while the
resources unpack.

The Microsoft refresh token, the name and the uuid are kept in the app's
`Library/Application Support/horizon/account.json`, readable by the app only and not shown in
the Files app; later starts sign in with it without asking. A refused token is forgotten and the
code comes back. Deleting the app deletes it.

## Where things are

The game folder is the app's Documents, visible in the Files app: `saves/`, `options.txt`,
`resourcepacks/`, and `home/logs/latest.log` and `home/crash-reports/` for bug reports.
`ios-resources-error.txt` appears there when unpacking the resources failed.

## Resource packs

On phones the pack screen has its own layout (`crates/horizon-client-render/src/pack_screen/
phone.rs`); desktops keep vanilla's two lists.

- *Your packs*: one scrolling list with Active (top wins), Available and Not loaded. A tap on a
  row turns the pack on or off; a drag only scrolls. Not loaded lists what in `resourcepacks/`
  isn't a pack, with the reason (`packs::problems`).
- *Browse*: Modrinth's resource packs, a page of 20 at a time, the next one as the list nears its
  end. Install takes the newest version made for this game, else the newest at all, and turns
  the pack on when it works with this version.
- *Import* (`pack_import.rs`): a pasted link, or *Choose a file*, the system's document picker
  (`packaging/ios/swift/PackPicker.swift`). Direct links are fetched as they are; Google Drive,
  Dropbox, pixeldrain and GitHub links are turned into their download addresses; a MediaFire page
  gives its download button's link. gofile, MEGA, CurseForge and Planet Minecraft are named as
  browser-only, since they keep their files from apps. What arrives must be a zip with a
  `pack.mcmeta`; one zipped a folder too deep is rewritten with that folder moved up.
- The keyboard comes up only when a box is tapped, and Return searches or imports.

## Touch controls

`crates/horizon-client/src/game/touch.rs`.

- In a screen: tap to click, swipe up or down to scroll, drag sideways (or hold, then drag) to
  drag, and tap a second finger while the first rests to right click.
- In the world: the left of the screen is a move stick that appears under the thumb (push past
  its edge to sprint), the buttons are Jump, Sneak, Use, Hit, pause, inventory, chat, drop,
  camera and the hotbar's previous and next, and a finger anywhere else turns the view.

A small Esc button at the top centre does what Escape does, in the world and in every screen.

Extra Settings (Ferrite) change the fingers:

- **Controls: Bedrock** lays the buttons out as Bedrock Edition does (`Style`,
  `Layout::new_styled`): Jump over Sneak at the right edge, Chat beside the menu button (Esc) at
  the top centre, the inventory at the hotbar's right end, and with the stick, Sprint. There is
  no Hit or Use. A finger on the world is `Role::World`: lifted before 280 ms without moving it
  is a tap (`touch_world_tap`: attack a mob, else use), held still it is a hold
  (`touch_world_hold`: use a mob once; an item used over time, such as food, a bow or a shield,
  is used while held; else the block breaks while held, with Bedrock's ring of 24 marks), and
  moved it turns the view. `touch_aims` picks where taps aim: along the finger's ray
  (`screen_ray`, through `aim()`) in single player and LAN worlds, at the crosshair on other
  servers, whose anti-cheat plugins flag breaking blocks the player doesn't face. The hotbar's
  slots are buttons: a tap picks the slot, a 1 second hold drops the stack (Ctrl+Q). Sneak holds
  the sneak key; a double tap locks it. Jump and Sneak show swim and fly icons in water and in
  flight. Its Edit HUD layouts are kept in `touch-controls-bedrock.json`.
- **Movement: D-pad** puts Bedrock's fixed D-pad in the stick's area: forward, back, left and
  right, and the diagonals beside the arrow held (as on Bedrock since 1.21.30, the back ones
  too). A finger starts it on an arrow. Forward tapped twice sprints.
- **Auto Sprint** sprints with the stick pushed to its edge, forward (else only past the edge).
- **Button Lock**: only Hit and Use turn the view when their finger slides; the other buttons
  hold still.
- **Gyro Aim** (Low, Medium, High): turning the phone turns the view, one to one at Low
  (Core Motion, `horizon-threads/src/ios_sensors.rs`).
- **Scroll Speed**: how far a swipe scrolls a menu.
- **Virtual Mouse**: a cursor you slide in menus, as on a trackpad.

**Edit HUD** (the title's button in Quit Game's place) moves, adds, removes and resizes the
buttons (`game/touch_editor.rs`). Besides the controller's actions there are keyboard ones: F1,
F2, F3, the F3 combinations (B, G, H, N, T, F4) and `/`, pressed through `horizon-ctl key`'s
path. The layout is kept in `touch-controls.json` in the game folder; Reset puts the defaults
back. Copy puts the layout on the clipboard as a code (`FERRITE-HUD1:` and base64), to share;
Paste takes one from the clipboard, even inside a longer message.

Controllers (Xbox, PlayStation, MFi, Switch Pro), keyboards and mice are read through Apple's
GameController framework (`horizon-threads/src/ios_gamecontroller.rs`).

## Heat and Game Mode

**Heat Guard** (Extra Settings, on by default, `game/heat.rs`) reads iOS's thermal state every
two seconds. At "serious" the frame rate is capped at 60, the world's resolution drops to 80%
of the player's and the render distance to 8; at "critical", 30 fps, 65% and 6. A step comes
back after 45 seconds cooler. Nothing is saved: the player's settings stay as they are.

The Info.plist says Ferrite is a game that supports Game Mode (`LSSupportsGameMode`, and the
older `GCSupportsGameMode` it replaced), which iOS turns on for games in full screen, sideloaded
ones too.

## What does not work

- Native Rust mods other than the ones built into the app, and the desktop launcher's mod
  browser.

## Checking it compiles without a Mac

`cargo check --target aarch64-apple-ios -p horizon-client --no-default-features --features
audio,system-allocator` type-checks everywhere once the C build scripts are given a stand-in
compiler (they need the iOS SDK). Linking needs macOS.
