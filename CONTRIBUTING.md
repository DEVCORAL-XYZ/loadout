# Helping out

Bug reports, ideas and code are all welcome. You don't need to be a Rust expert.

## Telling me about your gear

The most useful thing you can do is try Loadout on something I don't own. Open a
[device report](https://github.com/DEVCORAL-XYZ/loadout/issues/new?template=device.yml)
and paste in what "Copy device report" in Settings gives you, even if everything
works.

## Changing the code

```sh
SLINT_LIVE_PREVIEW=1 cargo run --features slint/live-preview
```

That runs the app and reloads the window whenever you save a file in `ui/`.

Before opening a pull request, run what the checks run:

```sh
cargo fmt
cargo clippy --all-targets -- -D warnings
cargo test
```

None of the tests need any hardware. They use a pretend mouse and headset from
`src/hidpp/fake.rs`, and press the window's buttons without showing it.

## Where things are

| File | What it does |
| --- | --- |
| `src/hidpp.rs` | Talks to devices |
| `src/engine.rs` | Decides what to send them, and puts it back afterwards |
| `src/games.rs` | Finds installed games and spots running ones |
| `src/config.rs` | Profiles and where they're saved |
| `src/ui.rs` | Connects the window to everything else |
| `ui/` | The window itself, in [Slint](https://slint.dev) |

## Making a release

1. Set the version in `Cargo.toml` and `packaging/arch/PKGBUILD`, and run
   `cargo check` so `Cargo.lock` follows.
2. Move what's under "Not released yet" in `CHANGELOG.md` to a heading for the new
   version, and add a `<release>` to `packaging/loadout.metainfo.xml`.
3. Try the build first: run the Release workflow by hand on GitHub, which makes the
   downloads without publishing them.
4. Push a tag like `v0.1.0`. GitHub builds the downloads and drafts a release.
   Check it, then publish it.
5. Put the source archive's checksum in the `PKGBUILD` with `updpkgsums`, and send
   it to the AUR.

## A few rules

- **Always put things back.** Whatever Loadout changes on a device has to go back to
  how it was, even after a crash.
- **Never write to a device's own memory**, change its firmware or turn on "host
  mode". That's how gear gets bricked or loses its function keys.
- Keep it simple. If something can be left out, leave it out.
- Say in the pull request what you tested it on.

Loadout is under the [GPL, version 3 or later](LICENSE), and so is anything you
add to it.
