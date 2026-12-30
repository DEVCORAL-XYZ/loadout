# What's changed

## 0.9.0, 30 December 2026

- Loadout speaks German, French, Spanish and Brazilian Portuguese, going by your
  desktop's language. Claude translated them and no native speaker has checked them yet,
  so please say if something reads oddly

## 0.8.0, 30 December 2026

- Loadout now has the last word over OpenRGB and other lighting apps. If one changes
  your lights while Loadout is using them, Loadout puts its own back. You can turn that
  off in Settings

## 0.7.0, 30 December 2026

- Give single keys their own colour. Set a keyboard's lighting to Solid, press Colour
  single keys on its page, then click keys or pick a group such as WASD. It's for
  keyboards that light each key separately, like the G915
- OpenRGB no longer paints over the keyboard the moment Loadout sets an effect
- A keyboard whose lights have gone to sleep wakes up when the profile changes

## 0.6.0, 30 December 2026

- Your keyboard can turn red while your mic is muted, and pulse orange when a battery
  is low. Both are off until you turn them on in Settings

## 0.5.0, 30 December 2026

- Loadout can tell you when there's a new version. It's off until you turn it on in
  Settings, then it asks GitHub once a day and mentions each version once

## 0.4.0, 30 December 2026

- Run a command when a game starts, and another when it closes. Press Commands on a
  profile's page to set them. They stay on your computer when you share a profile, and
  importing one never brings any in

## 0.3.0, 30 December 2026

- Solid colours fade from one to the next when the profile changes, instead of
  snapping. Mouse speed still changes straight away. You can turn it off in Settings

## 0.2.0, 30 December 2026

- Copy a device report from Settings, ready to paste into a bug report. It says what
  your gear can do, and leaves out serial numbers
- `loadout devices` says which version and distro you're on
- Fixed `loadout devices` sometimes misreading a device while Loadout is open

## 0.1.0, 29 December 2026

The first version. It can:

- Set mouse speed and lighting for each game, and put everything back afterwards,
  even after a crash
- Find games from Steam, Heroic, Lutris, Flatpak and your app menu, plus Minecraft
- Give each device its own settings: key brightness, and sidetone, equaliser and
  auto-off on headsets
- Show battery levels, and tell you once when one is low
- Copy, share and import profiles, and undo deleting one
- Switch profiles from the tray menu, a hotkey or a script, with tab completion in
  bash, zsh and fish
- Start when you log in
