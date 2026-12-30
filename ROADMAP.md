# Roadmap

What's being worked on, roughly in order. If something here matters to you, or
isn't here and should be, open an issue.

## Next

- **Button actions.** Make the extra mouse buttons and G-keys press other keys.
  Mice can report every button (feature `8110`), but stopping a button's normal
  job seems to need host mode and a changed button map. Getting that wrong can
  leave a mouse without its clicks, so it needs careful testing by hand first.

## Later

- **Checked translations, and more of them.** The German, French, Spanish and Brazilian
  Portuguese need a read by someone who speaks them.

## Not planned

- **A Flatpak.** Its sandbox hides which programs are running, so Loadout couldn't
  tell when a game starts. The AppImage runs on most distros instead.
- **Firmware updates.** A bad one can kill a device.
- **Changing the polling rate.** It needs a mode that breaks the function keys on
  some G915 keyboards.
- **Writing to a device's own memory.** Loadout's changes are meant to be
  temporary, so closing it always puts things back.
