# FoleyRec

Record sound effects on your phone while watching the footage, then drop them into Blender at
the frame they belong to.

- **Android app** (`app/`): load a video, scroll to a spot, hit record. The video plays and
  the phone records. Every take remembers the exact video time it started at.
- **Blender add-on** (`blender_addon/`): imports the takes as Speakers, each starting on the
  right frame.

See [PLAN.md](PLAN.md) for design decisions and the roadmap, and
[docs/FORMAT.md](docs/FORMAT.md) for the export format.

## Using it

### On the phone

1. **Load video** and pick the file (or use "Open with" / "Share" from a file manager).
2. Drag the timeline to scroll through the video. `−1 f` / `+1 f` step single frames.
3. Press the red button. The video plays from where you are; make the sound; press again to
   stop. The playhead jumps back to where the take started.
4. Tap ▶ on a take to hear it over the video. The pencil renames it, adds notes, or nudges
   its timing.
5. **Share** (top right) sends a `.foleyrec.zip` to your computer by whatever you like:
   Quick Share, Drive, email, USB. "Save ZIP to…" in the menu writes it to a folder instead.

Settings (⋮ menu): mute the video while recording (on by default, so its sound does not bleed
into the take; turn off with headphones), 3-second countdown, raw microphone, frame rate.

### In Blender

Install once: drag `dist/foleyrec_import-1.1.0.zip` onto the Blender window, or use
**Edit > Preferences > Get Extensions > ⌄ > Install from Disk**. Installing a newer zip the
same way replaces the old version.

Then **File > Import > FoleyRec (.zip, .json)** and pick the zip from the phone.

| Option | What it does |
| --- | --- |
| Add As | **Speakers** (one per take, timed by an NLA sound strip) or **Sequencer Strips** |
| Video Starts at Frame | The scene frame showing the video's first frame. Defaults to the scene's start frame. |
| Place Speakers At | 3D cursor, active camera, or world origin |
| Update Existing | Importing again re-times takes already in the scene instead of duplicating them |
| Pack Into .blend | Store the sounds inside the .blend |

Speakers are 3D sound sources: they get quieter with distance from the camera. Put them where
the sound comes from, or choose "Active Camera" for full volume.

If the .blend is saved, the sounds are unpacked to `foleyrec/<project>/` beside it; otherwise
next to the zip.

**Sidebar panel.** In the 3D Viewport press `N` and open the **FoleyRec** tab for a list of
the imported sounds in time order, with the frame each one starts on.

- Click a name to select that speaker and move the playhead to where the sound starts.
  Shift-click adds to the selection.
- ▶ jumps there and plays.
- The speaker icon mutes or unmutes the sound.

## Building

Requirements: Android Studio (or JDK 17+ and the Android SDK), Blender 4.2+ for the add-on.

```sh
# Android: debug APK at app/build/outputs/apk/debug/app-debug.apk
./gradlew assembleDebug
./gradlew installDebug          # onto a connected phone with USB debugging

# Blender add-on zip into dist/
blender --command extension build --source-dir blender_addon/foleyrec_import --output-dir dist
```

On Windows without `java` 17+ on the PATH, point `JAVA_HOME` at Android Studio's bundled JDK
first, e.g. `C:\Program Files\Android\Android Studio\jbr`.

## Tests

```sh
./gradlew testDebugUnitTest
blender --background --factory-startup --python blender_addon/tests/test_import.py
```

The Blender test imports a sample export, checks the frames, and mixes the scene's audio down
to confirm the sounds are *heard* at the recorded times.

## Licence

The Blender add-on is GPL-3.0-or-later, as add-ons that use Blender's Python API are.
