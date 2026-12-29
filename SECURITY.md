# Security

If you find a way for Loadout to be misused, please don't open a public issue.
Use [Report a vulnerability](https://github.com/DEVCORAL-XYZ/loadout/security/advisories/new)
instead, and I'll get back to you there.

Only the latest version gets fixes.

## What Loadout can touch

- **Your devices.** Its udev rule lets whoever is sitting at the computer use
  Logitech devices, and nothing else. Any program you run gets the same access,
  as with Solaar and most other device tools.
- **Your password, once.** Pressing Allow uses the desktop's own password window to
  put that rule in place. Loadout itself never runs as root and never sees the
  password.
- **A headset's mic**, only while "Hear headset mic" is on. The sound is thrown
  away, not saved.
- **The list of your running programs**, to notice when a game starts. It stays on
  your computer. Loadout never goes online.

Profiles people send you can only change settings that you could change yourself,
and every value is kept within what the device allows.
