# FoleyStudio

A desktop editor for putting sound effects on a video, frame by frame, and sending them to
Blender.

![FoleyStudio: the picture, the timeline with its rows of sounds, the palette's spectrogram and the selected sound's inspector](screenshots/foleystudio.png)

Open a video, mark the moments that need a sound, and place sound files against the picture.
Scrubbing is instant, the sound stays locked to the frame, and nothing stops the window while
it works. What you make goes to Blender as speakers that start on the right frames (or live,
with Blender following along), or into one WAV file for any other program.

- **Fast.** The picture is decoded ahead of the playhead and kept in memory, so stepping and
  scrubbing (backwards too) show frames at once. Playback follows the sound card's clock, so
  sounds stay on their frames.
- **A timeline for sounds.** Drag a sound to move it, drag its edges to trim it, cut it in two,
  fade it, draw its volume along its length, change its pitch and speed together or apart.
  Rows are made for you or set by hand. Undo goes 200 steps back.
- **A palette for long recordings.** A library file or a whole session of takes shows as a
  spectrogram: pick a part, hear it against the video, place it. Used parts are marked.
- **Cues and event groups.** Mark the frames that need a sound, a group per kind of sound
  (footsteps, door, cloth). Each group has its colour, its row, its mute and its mix.
- **Made for Blender.** **Save for Blender** writes a file the add-on imports as speakers or
  sequencer strips. Connected live, both programs show the same frame, and speakers follow your
  rig's bones.
- **Mix to WAV** for everything else: 16-bit, 24-bit or 32-bit float.
- **Any video ffmpeg can read** (H.264, HEVC, ProRes, MKV...), and WAV, FLAC, MP3 and other
  sound files.

Around it, in the same repository: a [Blender add-on](#blender-add-on), a
[phone app](#foleyrec-the-phone-app) for recording sounds while watching the footage, the
[editor as a web page](#the-editor-as-a-web-page) and a
[scrub video maker](#scrub-videos-instant-scrubbing).

## In this repository

| Part | Where | What |
| --- | --- | --- |
| **FoleyStudio** | `studio/` | The editor (Rust, egui). Developed and tested on Windows. |
| Blender add-on | `blender_addon/` | Imports the sounds as speakers, holds **Sound Scrub** and the live link with FoleyStudio |
| FoleyRec phone app | `app/` | Android: record a sound while the video plays; every take remembers its video time |
| Web editor | `tools/cue_editor/index.html` | The editor as one web page, with nothing to install |
| Scrub video maker | `tools/make_scrub_video` | Turns rendered frames into a video that steps instantly in both directions |
| File formats | [docs/FORMAT.md](docs/FORMAT.md) | The files all of these read and write |

[PLAN.md](PLAN.md) has the design decisions behind the phone app, the add-on and the formats.

## Contents

- [In this repository](#in-this-repository)
- [Getting started](#getting-started)
- [Using FoleyStudio](#using-foleystudio)
  - [Cues: marking the moments](#cues-marking-the-moments)
  - [Placing sounds](#placing-sounds)
  - [Shaping a sound](#shaping-a-sound)
  - [The palette](#the-palette)
  - [Event groups and rows](#event-groups-and-rows)
  - [Saving, sessions and files](#saving-sessions-and-files)
  - [The window](#the-window)
  - [FoleyStudio and Blender, live](#foleystudio-and-blender-live-with-sound-scrub)
- [Companions](#companions)
  - [Blender add-on](#blender-add-on)
  - [FoleyRec, the phone app](#foleyrec-the-phone-app)
  - [The editor as a web page](#the-editor-as-a-web-page)
  - [Scrub videos: instant scrubbing](#scrub-videos-instant-scrubbing)
- [Building](#building)
- [Tests](#tests)
- [Licence](#licence)

## Getting started

FoleyStudio needs Rust (stable, via [rustup](https://rustup.rs)) to build, and `ffmpeg` and
`ffprobe` on the PATH, or next to `FoleyStudio.exe`, to show video (for example
`winget install Gyan.FFmpeg`). Sounds, cues and the palette work without ffmpeg.

```sh
cd studio
cargo build --release           # studio/target/release/FoleyStudio.exe
```

Then:

1. **Open video…**, or drop the video on the window. A [scrub video](#scrub-videos-instant-scrubbing)
   steps instantly; any other video works too.
2. Step to a frame (`←` `→`) and press `M` to mark it with a cue, if you want to see the
   moments ahead of you.
3. Press `A` to add sound files on the frame showing, or drop them on the window.
4. Drag the blocks on the timeline into place; `Space` plays.
5. **Save for Blender** and import the file with the add-on, or **Mix to WAV**.
   **Save session** (`Ctrl+S`) keeps everything to pick up later.

Press `F1` or `?` for every keyboard shortcut. Files can also be passed on the command line
(`FoleyStudio.exe video.mp4 session.foleysession.zip`, or "Open with").

## Using FoleyStudio

### Cues: marking the moments

A cue marks a frame that needs a sound. Cues show on the timeline, and the phone app shows
them coming with a countdown (see [FoleyRec, the phone app](#foleyrec-the-phone-app)).

- Step to the exact frame with `←` `→` (hold `Shift` for a second at a time), `Space` plays.
- `M` puts a cue on the frame you are looking at. Give it a label if you like.
- Make a group per kind of sound (the `+` beside **Event groups**): footsteps, door, cloth.
  `1`-`9` highlight a group; new cues and sounds go to the highlighted one.
- `[` and `]` jump between cues; the arrows on a cue move it a frame; `Del` removes the
  selected one.
- If the video has sound, its waveform is drawn on the timeline, which makes impacts easy to find.
- **Save cues** writes `<video name>.foleycues.json`, for the phone app.
- **First frame is** (in the video's menu at the top): set this to your render's first frame
  number (Blender renders usually start at 1) and every frame number shown is the Blender
  frame. The frame rate is read from the file.

### Placing sounds

- Park the video on a frame and press `A` (or **Sound**, beside the transport), or just drop
  sound files on the window. They land on the frame showing, in the highlighted event group.
- Each sound is a block on the timeline under the cues. **Drag it** to move it. The video
  stays on the frame you parked on, so you can line the sound up against it. Sounds always
  sit on whole frames.
- The **Sounds** list in the side panel has every sound in time order, one line each. The
  selected sound opens an inspector there: **Start** (type a frame number to put it exactly
  there, the arrows nudge it a frame, **Here** starts it on the frame showing), volume, pitch,
  speed, fades, volume line, cutting, trim and its event group. The speaker button mutes it.
- **Recent** (the bar above the timeline) lists the last 12 sound files you added, for any
  video. Click one, or press `Shift`+`1`–`9`, to place it again on the frame showing, in the
  highlighted group. `✕` takes it off the list.
- **Several sounds at once**: `Ctrl`+click sounds (on the timeline or in the Sounds list) to
  add them to the selection or take them out, `Shift`+drag a box to select every sound it touches
  (`Ctrl`+drag over empty timeline adds them to the selection), or press `Ctrl+A` for all.
  Drag any of them and they all move together, keeping their spacing (they stop at the ends
  of the video). A click without dragging selects just that one; `Esc` selects none; `Del`
  removes all selected.
- **Copy and paste**: select one or more sounds and press `Ctrl+C` (or `Ctrl+X` to cut), park
  on another frame and press `Ctrl+V`. The earliest lands on that frame and the others keep
  their distance from it. Copies keep their volume, pitch, trims, fades, group and notes.
- The right mouse button scrubs the timeline like the left one, and over sounds too.
- **Undo and redo.** `Ctrl+Z` takes the last change back, `Ctrl+Y` (or `Ctrl+Shift+Z`) makes it
  again; the two arrows at the end of the Recent bar do the same, and a note over the picture
  says what was undone. Everything in the project is covered: cues, sounds (placing, moving,
  trimming, cutting, fades, volume, volume lines, pitch, speed, names, deleting, pasting), event groups, the
  timeline's rows and mix speakers, up to 200 steps back. A slider dragged or a name typed is
  one step. Undoing **Fill In–Out** brings In and Out back as well. The history starts when a
  video is opened or a session is loaded, and is not kept in files. The palette's own pick,
  zoom and boost are not part of it. While you type in a field, `Ctrl+Z` is that field's own.

### Shaping a sound

- **Drag either end of a block to trim it**, as in an editing program: the audio stays where
  it is in time and only that edge moves, to a whole frame (the cursor changes over an
  edge). Drag an edge back out to bring the cut part back, or press **Untrim** in the sound's
  inspector. Nothing is cut from your files: **Save for Blender** writes a trimmed WAV
  of each trimmed sound, and a session keeps the whole file so the trim can still be changed.
- **Auto fade** (in the bar above the timeline): when on, dragging a block's start edge also
  fades that end in, and dragging its end edge fades it out, over the length set beside it
  (10 ms to start with), so a cut does not click. The fade shows as a slope on the block, is
  heard on playback and is written into the trimmed WAV for Blender. Off, trims leave fades as
  they are; **clear** beside **Fades** in the inspector removes them, and an edge dragged back
  to the file's own start or end loses the fade Auto fade gave it.
- **Fade in / fade out on any sound**: type a length in milliseconds into **in** and **out**
  beside **Fades** in the inspector (trimmed or not). The sound rises from silence at its
  start and falls to silence at its end, heard straight away and written into the WAV for
  Blender. Each fade is at most half the sound (the inspector says "capped" if you ask for
  more). Auto fade never shortens a fade you set, and **Untrim** keeps it.
- **Volume and pitch**: volume from -40 to +12 dB, pitch from -24 to +24 semitones. You hear
  the change straight away; click the number beside a slider to put it back. Both go to
  Blender: speakers get them exactly, but a speaker cannot go above 100% volume, so a boost
  only survives as **Sequencer Strips**. Strips take the pitch as a retime to a whole number
  of frames, which is close but not exact on very short sounds.
- **Pitch and speed apart.** Beside the pitch slider is a link button. Linked (the default),
  pitch and speed move together like tape, so a higher sound is also shorter (its block on the
  timeline shrinks to match). Unlinked, each is its own: change the pitch and the length
  stays, or change the speed (25% to 400%) and the pitch stays, or both. The sound is then
  time-stretched (you see `≈` beside the speed), and that stretched audio is what is heard,
  mixed down and written into the file for Blender.
- **Cut a sound up.** Park the playhead inside a sound, select it and press `S` (or **Split
  here** in its inspector): it is cut in two there, and each piece is a sound of its own to
  move, trim, mute or delete, so cutting twice and deleting the piece in between takes a
  section out. To take a section out in one go, mark it with In and Out (`I` / `O`, or
  `Ctrl`+`Shift`+drag) and press `Shift`+`Del` (or **Remove In–Out**): the part of the
  selected sounds between them goes, and what is left stays where it was against the picture.
  Both work on every selected sound. Nothing is cut from the file: a piece is the whole file
  trimmed, so its edge drags back out over what was cut away. With **Auto fade** on, both
  sides of a cut get its fade. In Blender each piece is a speaker of its own (mix the group
  down for one).
- **Volume lines.** **Volume lines** (in the bar above the timeline, or `V`) shows a line on
  every sound: its volume along its length. Click the line to put a point on it and drag the
  point up or down for the volume there (a label shows it in dB; near the sound's own volume
  it snaps to ±0 dB), or along the sound to move it; the volume goes in a straight line from
  one point to the next. Double-click a point to take it away, or **clear** beside **Vol.
  line** in the inspector for all of them. The line is on a fader's scale, from silence at the
  bottom to +6 dB at the top, and works on top of the sound's **Volume**. While the lines show,
  the rows are tall enough to work on, and a block still drags and trims as usual away from
  its line. The waveform on the block shrinks where the line is low. The points stay on the
  audio they were put on when the sound is moved, trimmed, cut in two or changed in speed.
  It is heard straight away, mixed down, and written into the sound's file for Blender; a
  session and the draft keep the points.

### The palette

**Palette** (button at the top): load a long recording (a library file, a session of takes)
and it shows as a spectrogram under the timeline. Scroll on it to zoom, middle-drag or
`Alt`+drag to pan. Two ways to use it:

- **Pick, then place**: drag over the spectrogram to pick a part (drag the pick to move it,
  drag its edges to resize it), press **▶ Preview** (`P`) to hear it, then **Place at
  frame** (`Enter`) puts it on the frame showing, in the highlighted group.
- **Fill an In–Out range**: on the timeline press `I` and `O` (or **In** / **Out**, or
  `Ctrl`+`Shift`+drag across the timeline) to mark a range. The pick on the spectrogram now has
  exactly that length: drag it along the recording to find the right bit. To make the range
  longer or shorter, drag an In or Out bracket on the timeline, or an edge of the pick: that
  side grows or shrinks in both places, in whole frames, while the other side stays. **▶ Preview with
  video** plays the range with the pick over it; **Fill In–Out** places it at In. `Esc`
  clears In and Out.

**boost** (−12 to +24 dB) raises or lowers the pick: it is heard in Preview and written
into the placed part, so the sound's own volume still starts at 0 dB. Beside it, **peak**
shows how loud the pick gets with the boost and turns red when it would clip; **fit** sets
the most boost that does not clip. Click the dB readout to go back to 0.

**Used parts** show as an amber strip along the top of the spectrogram, so you can keep
picking fresh ones: dim for parts used before (in any video, or since deleted), bright for
parts on this video's timeline now. Hover the strip to see how often a part was used. A
pick that overlaps a used part is tagged "used 2× before" or "on the timeline". **forget
used** clears the history for that recording. The history is kept on this computer, per
recording.

The placed part is cut into a WAV of its own (with Auto fade on, faded where it was cut),
so the long file never goes into sessions or the Blender export. You can load several
sounds into the palette at once (**Load sound…** adds to it, and takes several files): each
gets a tab above the spectrogram, and clicking a tab or pressing `Alt`+`1`–`9` swaps to it.
Each sound keeps its own pick, zoom and boost while you swap. ✕ on a tab takes it off the
palette (the file on disk is untouched). The palette remembers its sounds: they are read
from where they are on disk rather than copied, so move one and it drops off the palette.
Drop sound files on the palette to load them there instead of placing them.

**The palette has a playhead of its own**, apart from the video's: the white line over the
spectrogram, with its handle on the ruler below. The ▶ at the start of the palette's bar
(or `Shift`+`Space`) plays the recording alone from there and pauses it there, while the
video stays where it is; at the end it starts over. **Drag with the right mouse button**
over the spectrogram (or with either button along the ruler) to slide the playhead and hear
what it passes, at the recording's own pitch however fast you go, to find a sound by ear.
The pick is left alone. A left click still puts the playhead there. `P` previews the pick;
without a pick it plays from the playhead. This works without a video open too.

### Event groups and rows

- **Own groups** (in the bar above the timeline): when on, every sound you add (a file, a
  Recent sound or a palette pick) gets a new event group of its own, named after it, instead
  of going into the highlighted group. Any one sound can also be moved into a new group of
  its own with **New group of its own…** in its group list.
- **Mute a group**: the speaker button on a group's card silences all its sounds at once.
  They are dimmed on the timeline, not heard here, and muted in Blender. Each sound's own
  mute is kept apart, so unmuting the group brings back exactly what was playing before.
- **Hide a group.** The eye button on a group card takes that group's sounds off the timeline
  and out of the Sounds list (the header counts them as hidden). With rows set by hand, its
  row goes too when no other group that shows is on it, and the rows left close up. Only what
  you see changes: the sounds still play and go to Blender. `Ctrl+A` selects the sounds in
  sight, and hiding a group takes its sounds out of the selection; a sound added to a hidden
  group shows the group again. Remembered in the draft and in sessions.
- **Mix down a group**: the mix button on a group's card (or **One speaker, this group
  mixed** in its **Speaker** list) makes **Save for Blender** write all its sounds as one
  WAV, on one speaker named "<group> mix" (under the group's object). The mix is rendered
  exactly as you hear it here: timing, trims, fades, volume and pitch. Muted sounds are left
  out. It is a 32-bit float WAV, so sounds that add up past full scale are not clipped.
  Re-importing in Blender (with "Update existing") swaps the group's separate speakers for
  the mix, and turning the mix off and saving again swaps them back. Your sounds stay
  separate in the editor and in sessions, so you can keep editing and mix again.
- **Rows of your own on the timeline.** By itself the timeline makes as many rows as it takes
  (up to 4), each sound going on the first row with room for it. **Rows** (in the bar above
  the timeline) › **Set by hand** lets you choose instead: how many rows there are (`−` / `+`,
  up to 12) and, with the numbered buttons beside each group, which row that group's sounds are
  on. Several groups can share a row, and the sounds in no group have a row too. The
  highlighted group's card has the same buttons (**Row**). Each row shows its number and its
  groups at its left end. Sounds that overlap on one row sit one over the other, and the row
  grows to hold them, so such a row is taller than the others; turn off **Rows grow where
  sounds overlap** in the menu for rows that are all the same height, the overlapping sounds
  sharing it. Only the look of the timeline changes: nothing is different in what
  plays or goes to Blender. Remembered in the draft and in sessions, and undone with `Ctrl+Z`.

### Saving, sessions and files

- **Save for Blender** saves `<video name>.foleyrec.zip`, the same kind of file the phone
  app shares. Import it with the [Blender add-on](#blender-add-on).
- **Mix to WAV** (beside the **Sounds** heading in the side panel) writes
  every sound that plays into one WAV file, for an editing program or anything else that is
  not Blender. It is mixed exactly as you hear it here: timing, trims, fades, volume (lines
  and mix speakers' too), pitch and speed. Muted sounds are left out; the sounds of hidden
  groups are in it, as they still play. The file starts where the video starts, so it lines
  up with the video when both start together, and runs to the video's end, or to the end of
  the last sound if that is later. It is 48 kHz, stereo if any sound in it is. Choose
  **16-bit**, **24-bit** (to start with) or **32-bit float**: sounds that add up past full
  scale are clipped in the first two, and the note over the picture then says by how much, so
  you can turn them down or mix to float, which keeps everything. **With the video's own
  sound** puts that into the mix as well. Nothing in the project changes.
- **Save session** (or `Ctrl+S`) writes `<video>.foleysession.zip`: every cue, sound and
  setting, to pick up later, on this or another computer, with **Load…**. You can load it
  before opening the video; the editor then asks for that video. The video itself is not in
  the file. A session is also a normal export, so Blender can import it as it is.
- **Drafts.** What is on the timeline is also kept by itself per video, audio included, so
  reopening the same video brings it back. Drafts, the Recent list, the palette and settings
  are kept in `%APPDATA%\FoleyStudio`.
- **Load…** takes a session, a cue file, or a `.foleyrec.zip` from the phone (or one saved
  here earlier): its takes appear on the timeline alongside what you placed, so everything
  goes to Blender as one project.
- **New** clears everything (video, cues, sounds, the palette's sounds and this video's
  draft) for a fresh start. The Recent list and your settings stay. Save the session first
  if you want to keep what is there.
- **Every open and save dialog remembers its own folder**: Open video, Load…, adding sounds,
  the palette, Save session, Save cues and Save for Blender each start where you last used
  that one.
- Open files with the buttons, by dropping them on the window, or by passing them on the
  command line (`FoleyStudio.exe video.mp4 session.foleysession.zip`, or "Open with").

### The window

- **Sizes are yours.** Drag the small grip over the timeline to make it taller or lower, and
  the one over the palette for a taller spectrogram; the picture gets what is left (some of it
  always stays). Drag the side panel's left edge to make it wider. A double-click on any of
  the three goes back to its own size. On the timeline, rows that do not all fit **scroll**:
  `Ctrl`+scroll, the bar at their right, or a middle / `Alt` drag (which also pans).
  `Alt`+scroll makes the **rows taller or lower** (16 to 120 px; also **Rows** › **Row
  height**). The strip over the rows, with the video's waveform and the cues, is low when the
  video has no sound; drag the line under it to size it (double-click: its own height again).
  These sizes are settings of the app, not of a session.
- Not (yet) there: pasting sound files copied in Explorer with `Ctrl+V` (drop them instead),
  and a drop counts as "on the palette" by where the pointer was last seen.

### FoleyStudio and Blender, live (with Sound Scrub)

FoleyStudio and Blender can work as one: the same frame in both, speakers in Blender that follow
your rig's bones, and the sound played where you want it.

**Set up:** nothing more than the FoleyRec add-on (1.7 or later, see
[Blender add-on](#blender-add-on) below): the link is part of its Sound Scrub.

**Connect:** with FoleyStudio open, in Blender's 3D view press `N`, open the **FoleyRec** tab,
and press **Connect** in the **FoleyStudio** panel (under Sound Scrub). The **Blender** chip at the top of
FoleyStudio turns teal. It works in an original file and in a Sound Scrub scrub copy.

- **Frames:** scrub, step or play in either program and the other follows ("Video starts at
  frame" in the Blender menu, the same as "First frame is", lines them up).
- **An empty per group:** every event group has an empty in Blender, named and coloured after
  it, and the group's speakers (or its mix) are its children. Fix the empty to something, parent
  it, animate it or give it constraints in Blender, and the speakers follow; FoleyStudio leaves the
  empty alone from then on, unless you change the group's **Follows**.
- **What a speaker follows:** in the highlighted event group, **Follows** picks a bone (or any
  object) from the Blender scene, searchable: the group's empty goes there. A sound's inspector can
  give one sound a bone of its own. A group that follows nothing starts its empty on the camera,
  so it plays at full volume. In a scrub copy a bone is followed through Sound Scrub's bone empty
  (add the bone to **Bone Empties** if it is missing), and **Export Sounds** takes the empties and
  speakers to the original: on the real bone, with their constraints pointing at real bones. The
  FoleyRec importer's "Group by Event Group" uses the same empties.
- **Speakers in Blender:** every sound is a speaker in a "FoleyStudio: <project>" collection,
  kept up to date as you edit (turn it off in the Blender menu). **In Blender** in the side panel
  lists the scene's speakers and what each follows; your own speakers are never touched.
- **Where the sound plays** (Blender menu): **FoleyStudio** (Blender is muted and follows), or
  **Blender, in 3D**: FoleyStudio goes silent, Play runs Blender's playback, and you hear the
  speakers as Blender places them (louder near the camera).
- **Mix speakers (non-destructive):** in **Mix speakers**, add one, set what it follows and its
  level; then choose it as the **Speaker** of one or more event groups. Their sounds play as one
  mix on one speaker in Blender. Nothing is cut or changed: the mix is rendered again from the
  sounds whenever you change them, and Save for Blender includes it as one take. A group can
  also be mixed on its own ("One speaker, this group mixed").

The sound files Blender plays are written to `foleystudio/<project>/` beside the .blend (beside
the original, for a scrub copy); **Clean up files** in the Blender menu deletes the ones no
speaker uses any more.

## Companions

FoleyStudio works on its own. These go with it.

### Blender add-on

The add-on (`blender_addon/`, named **FoleyRec** in Blender) imports what FoleyStudio and the
phone app save, and holds **Sound Scrub** (a light scrub copy of a heavy scene, for placing
sounds) and the live link with FoleyStudio.

Install once: build the zip (see [Building](#building)) and drag
`dist/foleyrec_import-1.7.0.zip` onto the Blender window, or use
**Edit > Preferences > Get Extensions > ⌄ > Install from Disk**. Installing a newer zip the
same way replaces the old version.

Since 1.7 the add-on includes **Sound Scrub**: if you had it installed on its own
(`sound_scrub.py` in Blender's add-ons folder), remove that copy and untick "Sound Scrub Copy"
in the add-ons list, or the two register the same things. Everything is in one sidebar tab,
**FoleyRec**: the list of imported sounds, Sound Scrub, and the FoleyStudio link. Scrub copies
and settings saved with the old Sound Scrub keep working (its names are unchanged), and
RemoteRender finds it inside the extension.

Then **File > Import > FoleyRec (.zip, .json)** and pick the zip from FoleyStudio or the phone.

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

### FoleyRec, the phone app

An Android app (`app/`) for performing the sounds yourself: load the video on the phone,
scroll to a spot, hit record. The video plays and the phone records, and every take remembers
the exact video time it started at. Its takes open in FoleyStudio (**Load…**) and import
straight into Blender.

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

**Cues: knowing when to make the sound.** Reacting to what you see always lands late. Cues
let you see the moment coming. Mark them in FoleyStudio, **Save cues**, and send that file to
the phone along with the video (USB, Drive, Quick Share). In the app, open the project,
⋮ > **Import cues...**, and pick the file.

- A lane appears under the picture. Markers slide toward the white line; the event is the
  instant a marker touches it.
- In the last second before each cue, a ring over the corner of the picture empties and
  counts 3-2-1, then flashes.
- The button left of the record button chooses which group to follow (or all, or none).
- **◀ ▶** right of the record button park the video two seconds before the previous / next cue,
  ready to press record and watch it arrive.
- A take recorded while one group is selected belongs to that group (shown beside its name;
  change it with ⋮ > Edit). In Blender, each group's sounds are gathered under one object.

**Just recording a sound.** The **Sound recorder** tab on the front page is a plain recorder:
press the red button, press it again to stop. Each sound is listed with its length and when
it was made; tap ▶ to play it (with a scrub bar), the share icon to send it, and ⋮ to save it
to a folder, rename or delete. Recording stops and saves if you switch tabs or leave the app;
it does not carry on in the background.

**WAV or FLAC.** Everything is recorded and kept on the phone as WAV. **Share as FLAC** (the
gear on the front page, or Settings in a project) changes what is *sent*: exported takes and
shared recordings go out as FLAC instead. FLAC is lossless, so the audio is bit-for-bit the
same, and the files are typically a fifth to a half of the size. Blender reads both.

### The editor as a web page

`tools/cue_editor/index.html` is the editor FoleyStudio grew out of, as one web page: open it
in Chrome or Edge (double-click it; there is nothing to install or run, and nothing is
uploaded) and drop the video on it. It marks cues, places, trims and fades sounds, has the
palette, group mixes and sessions, with the same keys, and it reads and writes the same
files: a session or cue file saved by either opens in the other. What is different from
FoleyStudio:

- It plays what the browser can play, and guesses the frame rate; stepping is only instant
  with a [scrub video](#scrub-videos-instant-scrubbing).
- A sound's settings are on its card in the Sounds list (**frame**, `-1f` / `+1f`, **here**,
  **M**, **vol**, **pitch**, **fade in** / **out**, **untrim**, **no fade**), and a group has
  **M** and **mix** buttons. The add button is **+ Sound here**, and the header has
  **New session**.
- Pitch works like tape speed only: a sound whose pitch and speed are apart plays as tape, at
  its pitch.
- No undo, hidden groups, rows set by hand, cutting, volume lines, Mix to WAV, mix speakers,
  palette playhead, panels to resize or live link with Blender.
- Your work, the Recent list, the palette's sounds and its used parts are kept in the
  browser, per video, audio included (only in that browser). **Save cues** and the other
  saves are downloads; in Chrome and Edge every open and save dialog remembers its own
  folder, other browsers download to the usual folder instead.
- WAV and FLAC files start exactly on the sample; MP3 and other lossy formats can add a few
  milliseconds of padding at the head.

### Scrub videos: instant scrubbing

Ordinary video stores most frames as changes from earlier ones, so jumping to a frame means
decoding a run of frames first. That is the lag when scrubbing, worst going backwards. A video
in which every frame is a keyframe has no such lag. FoleyStudio keeps decoded frames in memory
around the playhead, so it copes with any video, but a scrub video is instant everywhere, and
it is what the phone app and the web editor need.

- **From rendered frames** (PNG and so on): drag the frames folder onto
  `tools/make_scrub_video.bat`, type the frame rate, and it writes `<folder>_scrub.mp4` next to
  the folder. Or: `python tools/make_scrub_video.py path/to/frames --fps 60`.
- **From an existing video**: drag the video onto the same file.
- **Straight from Blender**: in Output > Encoding set *Keyframe Interval* to 1 and
  *Max B-frames* to 0.

Timing is unchanged: frame N of the scrub video is frame N of the source, so sounds still
land on the right Blender frames. The tool prints the number of the first frame it used; that
is the value for "First frame is" in FoleyStudio and "Video Starts at Frame" when importing
into Blender. It scales to 720p by default (`--height 0` keeps the size). It needs ffmpeg.

## Building

FoleyStudio needs Rust (stable, via [rustup](https://rustup.rs)):

```sh
cd studio
cargo build --release           # studio/target/release/FoleyStudio.exe
```

The Blender add-on needs Blender 4.2+, the phone app Android Studio (or JDK 17+ and the
Android SDK):

```sh
# Blender add-on zip into dist/
blender --command extension build --source-dir blender_addon/foleyrec_import --output-dir dist

# Android: debug APK at app/build/outputs/apk/debug/app-debug.apk
./gradlew assembleDebug
./gradlew installDebug          # onto a connected phone with USB debugging
```

The web editor is a single HTML file with no build step.

On Windows without `java` 17+ on the PATH, point `JAVA_HOME` at Android Studio's bundled JDK
first, e.g. `C:\Program Files\Android\Android Studio\jbr`.

## Tests

```sh
cd studio && cargo test
blender --background --factory-startup --python blender_addon/tests/test_import.py
blender --background --factory-startup --python blender_addon/tests/test_sound_scrub.py -- dist/foleyrec_import-1.7.0.zip
./gradlew testDebugUnitTest
```

FoleyStudio's tests check the file formats against the test exports (sessions round-trip
exactly, Blender exports and mixes match docs/FORMAT.md) and drive the real app with simulated
mouse and keys: scrubbing, cues, moving and trimming sounds, selection, copy and paste, In and
Out, zoom, playback, drafts, placing palette picks, undo and redo, the palette's playhead,
the timeline's rows, scrolling and sizing the timeline and the panels, cutting sounds, volume
lines and Mix to WAV. They read a folder of test footage that is not in the repository
(`test_recordings/`), so most of them only run where that folder is.

`test_sound_scrub.py` installs the built extension into a temporary repository, enables it and
bakes a real scrub copy through it (build the zip first, as under Building).
The Blender import test imports a sample export, checks the frames, and mixes the scene's
audio down to confirm the sounds are *heard* at the recorded times.

## Licence

The Blender add-on is GPL-3.0-or-later, as add-ons that use Blender's Python API are.
