<p align="center">
  <picture>
    <source media="(prefers-color-scheme: light)" srcset="media/logo/loadout-on-light.svg">
    <img src="media/logo/loadout-on-dark.svg" alt="Loadout" width="360">
  </picture>
</p>

<p align="center"><b>A different setup for every game.</b><br>
Automatic profiles for Logitech G gear on Linux.</p>

![Loadout switching profiles](media/video/loadout-demo.gif)

I wanted G HUB on Linux, and most of all the bit where your mouse and lighting
change depending on what you're playing. So this is that.

You make a profile, pick a colour and a mouse speed, and tell it which game it's
for. When the game starts, Loadout switches over. When you close it, everything
goes back to how it was.

## What it does

- Sets mouse DPI and lighting for each game: solid, breathe, cycle, wave, ripple
  or off
- Gives single keys their own colour, like WASD, on keyboards such as the G915
- Fades from one solid colour to the next as a game starts
- Finds your Steam, Heroic (Epic, GOG, Amazon), Lutris, Flatpak and desktop games,
  and Minecraft. Anything else, just type the program's name
- Runs a command when a game starts and another when it closes, like opening OBS
- Lets each device have its own settings, like keyboard brightness, or the
  equaliser, sidetone and auto-off on a headset
- Shows DPI and battery live, plus firmware versions
- Turns your keyboard red while your mic is muted, or pulses it orange when a battery
  is low, if you turn those on
- Tells you when there's a new version, if you ask it to
- Tells you once when a battery is running low, and never nags
- Copies profiles, and turns them into text you can send to a friend
- Speaks English, German, French, Spanish and Brazilian Portuguese
- Sits in the system tray, where you can switch profile and see your batteries

## Will it work with my stuff?

It's early days. I've got a G502 HERO, a G915 TKL and a PRO X Wireless, so those
are what it's been tested on.

I've also gone through the [device reports](https://github.com/pwr-Solaar/Solaar/tree/master/docs/devices)
that Solaar's users have sent in, and at how HeadsetControl talks to headsets. Going
by those, this gear works the same way and should be fine, but nobody has tried it
with Loadout yet:

| | Should work |
| --- | --- |
| Mice | G Pro Wireless, PRO X Wireless, PRO X 2, G304, G305, G502 (all of them), G604, G703, G903 |
| Keyboards | G213, G515 TKL, G815, G915 |
| Headsets | G535, G633, G635, G733, G933, G935 |

Each one only shows the settings it has. The G613 has no lights to change, so all
you'd get is its battery. The G600 and the PRO X 2 headset talk differently and
won't work.

If you try something, open an issue and tell me how it went. "Copy device report" in
Settings gives you the details to paste in, and so does `loadout devices`.

**Got a PRO X Wireless?** On firmware 12.01.B0203, changing the equaliser has been
[reported to send the headset into a restart loop](https://github.com/pwr-Solaar/Solaar/issues/3323),
so Loadout leaves it alone on that version. Mine is on 12.02.B0212 and it's fine.

## Installing

Get it from the [latest release](https://github.com/DEVCORAL-XYZ/loadout/releases/latest):

| You're on | Download | Then |
| --- | --- | --- |
| Debian 12, Ubuntu 22.04, or newer | `.deb` | `sudo apt install ./loadout_*.deb` |
| Fedora | `.rpm` | `sudo dnf install ./loadout-*.rpm` |
| Anything else | `.AppImage` | `chmod +x Loadout-*.AppImage`, then open it |

There's also a `.tar.gz` with an install script, and a `PKGBUILD` for Arch in
[`packaging/arch`](packaging/arch). The AppImage asks for permission to use your
gear the first time.

To build it yourself you need [Rust](https://rustup.rs) 1.96 or newer, and the
fontconfig headers (`libfontconfig-dev` on Debian and Ubuntu, `fontconfig-devel` on
Fedora):

```sh
git clone https://github.com/DEVCORAL-XYZ/loadout
cd loadout
cargo build --release
sudo packaging/install.sh
```

Then open Loadout from your app menu. To have it start with your desktop, turn on
"Start when I log in" in Settings. If you installed it with the script,
`sudo packaging/install.sh --remove` takes it out again.

## Keyboard shortcuts

| Keys | |
| --- | --- |
| Ctrl+N | New profile |
| Ctrl+D | Duplicate the one you're on |
| Ctrl+Z | Bring back the one you just deleted |
| Ctrl+, | Settings |
| Alt+Up, Alt+Down | Move the profile you've tabbed to |

Tab and the arrow keys reach everything else.

## Switching from a hotkey

You can change profile without opening the window, which is handy for a keyboard
shortcut or a Stream Deck:

```sh
loadout profiles     # lists them, with a * by the one in use
loadout use Xonotic
loadout next         # goes round them one at a time
```

In bash, zsh and fish, Tab fills in the names for you.

## Good to know

- **Order matters.** If two games are open, the profile higher up the list wins.
  Drag profiles to move them, or use Alt with the up and down arrows.
- **Loadout wins over OpenRGB.** If another app changes your lights while Loadout is
  using them, Loadout puts its own back. "Put my lighting back when another app changes
  it" in Settings turns that off. To leave the lights to OpenRGB altogether, keep
  lighting on Default.
- **The red keyboard follows your desktop's mute.** That's the mic picked in your sound
  settings. Muting yourself inside Discord, or with a button on the headset, doesn't
  count. It needs WirePlumber's `wpctl`, which most distros with PipeWire have.
- **Your mic will show as in use** if you turn on "Hear headset mic". The PRO X
  only plays your voice back while something is using its mic, so Loadout holds it
  open and throws the audio away. Nothing is recorded. It needs `pw-dump` and
  `pw-record` from PipeWire.
- **It only goes online if you ask it to.** "Ask GitHub about new versions" in
  Settings is off at first. It needs `curl`, and sends nothing about you.
- **Shared profiles can't run anything.** Commands are left out when you share a
  profile, and ignored in any you import.
- **You can see the polling rate but not change it.** The G502 refuses unless you
  switch it into a mode that breaks the function keys on the G915.
- **No firmware updates, on purpose.** A bad one can kill a device.
- **If Loadout crashes or gets killed**, it puts your settings back the next time it
  runs. Until then, turning the mouse or keyboard off and on again does it too.
- **Single keys can have their own colour** on keyboards that light each one, while the
  lighting is Solid. Waves and other effects use the whole keyboard.
- **Waves and ripples need a keyboard that has them.** Everything else shows the
  closest thing it can do.

Button remapping and G-key macros aren't in yet.

## Messing with the code

It's Rust, with [Slint](https://slint.dev) for the interface. This runs it with
live reload, so anything you save in `ui/` shows up straight away:

```sh
SLINT_LIVE_PREVIEW=1 cargo run --features slint/live-preview
```

Changes in `src/` need a restart. `hidpp.rs` talks to the devices, `engine.rs`
decides what to send them, `games.rs` spots what you're playing, and `ui.rs`
connects it all to the window. Your profiles are saved in
`~/.config/loadout/config.json`.

The translations are in `lang/`. Claude wrote them, so if you speak one of those
languages and something reads oddly, a correction would be very welcome.

Logos and screenshots are in [`media/`](media/README.md) if you want to write
about it.

## Built with Claude

I used [Claude](https://claude.com/claude-code), Anthropic's AI, as an agent on
this project. It tests Loadout and hunts for bugs: it runs the app on a hidden
screen, clicks through every control, and reads the settings back from my real
mouse, keyboard and headset to check they changed and went back afterwards. It
also wrote a lot of the code, with me deciding what to build and trying it out.

If you find something it missed, please open an issue.

## Credits

Loadout wouldn't exist without other people's work:

- [Solaar](https://github.com/pwr-Solaar/Solaar) is the big one. Most of what I
  know about how Logitech devices talk came from there, including the numbers for
  turning battery voltage into a percentage. If you want pairing and deeper device
  settings, use Solaar.
- [HeadsetControl](https://github.com/Sapd/HeadsetControl), where
  [one bug report](https://github.com/Sapd/HeadsetControl/issues/526) explained why
  I couldn't hear my own mic on the PRO X.
- [Slint](https://github.com/slint-ui/slint) draws the whole interface.
- [g810-led](https://github.com/MatMoul/g810-led) had the right way to send the wave
  effect to a keyboard.
- [ksni](https://github.com/iovxw/ksni) does the system tray icon.
- [zbus](https://github.com/z-galaxy/zbus) shows the low battery notices.
- [PipeWire](https://gitlab.freedesktop.org/pipewire/pipewire) handles the headset
  mic.
- [serde](https://github.com/serde-rs/serde),
  [serde_json](https://github.com/serde-rs/json),
  [anyhow](https://github.com/dtolnay/anyhow) and
  [libc](https://github.com/rust-lang/libc) do the boring but important bits.
- [Inter](https://github.com/rsms/inter) is the font in the app, the logo and the
  banners.

Loadout is a personal project. It isn't made or endorsed by Logitech.

Licensed under GPL-3.0-or-later.
