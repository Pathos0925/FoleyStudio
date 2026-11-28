# FoleyRec

Record sound effects on your phone while watching the footage, then drop them into Blender at
the frame they belong to.

- **Android app** (`app/`): load a video, scroll to a spot, hit record. The video plays and
  the phone records. Every take remembers the exact video time it started at.
- **Blender add-on** (`blender_addon/`): imports the takes as Speakers, each starting on the
  right frame.
- **Sound recorder**: a second tab in the app for recording a sound on its own, with no video.
- **Scrub video maker** (`tools/make_scrub_video`): turns rendered frames into a video that
  steps instantly in both directions.
- **Editor for the computer** (`tools/cue_editor/index.html`): a page you open in a browser to
  mark the moments that need a sound (the app then shows them coming, with a countdown), and
  to place sound files on the timeline by hand and send them to Blender.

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

**Hearing only what you want.** Each take has **S** and **M** buttons, like a mixing desk:
**M** mutes it (remembered, and it arrives muted in Blender), **S** plays only that take
until you tap it again. Both work while the video is playing.

Settings (⋮ menu): mute the video while recording (on by default, so its sound does not bleed
into the take; turn off with headphones), 3-second countdown, raw microphone, frame rate,
share as FLAC.

### Just recording a sound

The **Sound recorder** tab on the front page is a plain recorder: press the red button, press
it again to stop. Each sound is listed with its length and when it was made; tap ▶ to play it
(with a scrub bar), the share icon to send it, and ⋮ to save it to a folder, rename or delete.

Recording stops and saves if you switch tabs or leave the app; it does not carry on in the
background.

### WAV or FLAC

Everything is recorded and kept on the phone as WAV. **Share as FLAC** (the gear on the front
page, or Settings in a project) changes what is *sent*: exported takes and shared recordings
go out as FLAC instead. FLAC is lossless, so the audio is bit-for-bit the same, and the files
are typically a fifth to a half of the size. Blender reads both.

### Instant scrubbing

Ordinary video stores most frames as changes from earlier ones, so jumping to a frame means
decoding a run of frames first. That is the lag when scrubbing, worst going backwards. A video
in which every frame is a keyframe has no such lag.

- **From rendered frames** (PNG and so on): drag the frames folder onto
  `tools/make_scrub_video.bat`, type the frame rate, and it writes `<folder>_scrub.mp4` next to
  the folder. Or: `python tools/make_scrub_video.py path/to/frames --fps 60`.
- **From an existing video**: drag the video onto the same file.
- **Straight from Blender**: in Output > Encoding set *Keyframe Interval* to 1 and
  *Max B-frames* to 0.

Use the resulting file in the app and in the cue editor. Timing is unchanged: frame N of the
scrub video is frame N of the source, so sounds still land on the right Blender frames. The
tool prints the number of the first frame it used; that is the value for "Video Starts at
Frame" when importing into Blender. It scales to 720p by default (`--height 0` keeps the size).

### Cues: knowing when to make the sound

Reacting to what you see always lands late. Cues let you see the moment coming.

**1. Mark the moments on the computer.** Open `tools/cue_editor/index.html` in Chrome or Edge
(double-click it; there is nothing to install or run, and nothing is uploaded) and drop the
video on it.

- Step to the exact frame with `←` `→` (hold `Shift` for a second at a time), `Space` plays.
- `M` puts a cue on the frame you are looking at. Give it a label if you like.
- Make a group per kind of sound (**+ Group**): footsteps, door, cloth. `1`-`9` switch groups.
- `[` and `]` jump between cues; `-1f` / `+1f` on a cue move it; `Del` removes the selected one.
- If the video has sound, its waveform is drawn on the timeline, which makes impacts easy to find.
- **Save cues** downloads `<video name>.foleycues.json`. Your work is also kept in the browser
  per video, so reopening the same video brings the cues back.

**2. Send that file to the phone** along with the video (USB, Drive, Quick Share).

**3. In the app**, open the project, ⋮ > **Import cues...**, and pick the file.

- A lane appears under the picture. Markers slide toward the white line; the event is the
  instant a marker touches it.
- In the last second before each cue, a ring over the corner of the picture empties and
  counts 3-2-1, then flashes.
- The button left of the record button chooses which group to follow (or all, or none).
- **◀ ▶** right of the record button park the video two seconds before the previous / next cue,
  ready to press record and watch it arrive.
- A take recorded while one group is selected belongs to that group (shown beside its name;
  change it with ⋮ > Edit). In Blender, each group's sounds are gathered under one object.

### Placing sound files by hand, on the computer

The same page (`tools/cue_editor/index.html`) also places existing sound files against the
video, without the phone and without scrubbing a heavy .blend. Use a scrub video (above) and
stepping is instant.

- Park the video on a frame and press `A` (or **+ Sound here**), or just drop sound files on
  the page. They land on the frame showing, in the highlighted event group.
- Each sound is a block on the timeline under the cues. **Drag it** to move it; the picture
  follows so you can see the frame it starts on. Sounds always sit on whole frames.
- In the **Sounds** list: type a **frame** number to put a sound exactly there, `-1f` / `+1f`
  to nudge, **here** to start it on the frame showing, **M** to mute, and a drop-down for its
  event group.
- **First frame is**: set this to your render's first frame number (Blender renders usually
  start at 1) and every frame number on the page is the Blender frame.
- Play to hear the sounds over the video.
- **Save for Blender** downloads `<video name>.foleyrec.zip`, the same kind of file the phone
  shares. Import it as below.
- **Load…** takes a cue file, or a `.foleyrec.zip` from the phone (or one saved here earlier):
  its takes appear on the timeline alongside what you placed, so everything goes to Blender as
  one project.

What you place is remembered in the browser per video, audio included, so reopening the same
video brings it back. WAV and FLAC files start exactly on the sample; MP3 and other lossy
formats can add a few milliseconds of padding at the head.

### In Blender

Install once: drag `dist/foleyrec_import-1.5.0.zip` onto the Blender window, or use
**Edit > Preferences > Get Extensions > ⌄ > Install from Disk**. Installing a newer zip the
same way replaces the old version.

Then **File > Import > FoleyRec (.zip, .json)** and pick the zip from the phone.

| Option | What it does |
| --- | --- |
| Add As | **Speakers** (one per take, timed by an NLA sound strip) or **Sequencer Strips** |
| Video Starts at Frame | The scene frame showing the video's first frame. Defaults to the scene's start frame. |
| Place Speakers At | 3D cursor, active camera, or world origin |
| Group by Event Group | Each event group gets one parent object (an Empty named after the group) with its speakers underneath. Move, rotate or hide the parent and the group follows; every speaker is still its own sound with its own strip |
| Update Existing | Importing again re-times takes already in the scene instead of duplicating them |
| Pack Into .blend | Store the sounds inside the .blend |

Speakers are 3D sound sources: they get quieter with distance from the camera. Put them where
the sound comes from, or choose "Active Camera" for full volume.

If the .blend is saved, the sounds are unpacked to `foleyrec/<project>/` beside it; otherwise
next to the zip.

**Sidebar panel.** In the 3D Viewport press `N` and open the **FoleyRec** tab for a list of
the imported sounds in time order, with the frame each one starts on. Sounds are boxed by
event group; clicking a group's name selects its parent object.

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

The cue editor is a single HTML file with no build step.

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
