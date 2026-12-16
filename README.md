# FoleyRec

Record sound effects on your phone while watching the footage, then drop them into Blender at
the frame they belong to.

- **Android app** (`app/`): load a video, scroll to a spot, hit record. The video plays and
  the phone records. Every take remembers the exact video time it started at.
- **Blender add-on** (`blender_addon/`): imports the takes as Speakers, each starting on the
  right frame. It also holds **Sound Scrub** (a light scrub copy of a heavy scene, for placing
  sounds) and the live link with FoleyStudio.
- **Sound recorder**: a second tab in the app for recording a sound on its own, with no video.
- **Scrub video maker** (`tools/make_scrub_video`): turns rendered frames into a video that
  steps instantly in both directions.
- **Editor for the computer** (`tools/cue_editor/index.html`): a page you open in a browser to
  mark the moments that need a sound (the app then shows them coming, with a countdown), and
  to place sound files on the timeline by hand and send them to Blender.
- **FoleyStudio** (`studio/`): the same editor as a desktop program, built for speed: instant
  scrubbing, sound that stays locked to the picture, and nothing that stops the window while it
  works. It reads and writes the same files as the page.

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
- Each sound is a block on the timeline under the cues. **Drag it** to move it. The video
  stays on the frame you parked on, so you can line the sound up against it. Sounds always
  sit on whole frames.
- **Drag either end of a block to trim it**, as in an editing program: the audio stays where
  it is in time and only that edge moves, to a whole frame (the cursor changes over an
  edge). Drag an edge back out to bring the cut part back, or press **untrim** in the
  Sounds list. Nothing is cut from your files: **Save for Blender** writes a trimmed WAV
  of each trimmed sound, and a session keeps the whole file so the trim can still be changed.
- **Auto fade** (next to Recent): when ticked, dragging a block's start edge also fades that
  end in, and dragging its end edge fades it out, over the length set beside it (10 ms to
  start with), so a cut does not click. The fade shows as a slope on the block, is heard on
  playback and is written into the trimmed WAV for Blender. Unticked, trims leave fades as
  they are; **no fade** in the Sounds list removes them, and an edge dragged back to the
  file's own start or end loses the fade Auto fade gave it.
- **Fade in / fade out on any sound**: type a length in milliseconds into **fade in** and
  **out** on the sound's card in the Sounds list (trimmed or not). The sound rises from
  silence at its start and falls to silence at its end, heard straight away and written into
  the WAV for Blender. Each fade is at most half the sound (the card says "capped" if you ask
  for more). Auto fade never shortens a fade you set, and **untrim** keeps it.
- In the **Sounds** list: type a **frame** number to put a sound exactly there, `-1f` / `+1f`
  to nudge, **here** to start it on the frame showing, **M** to mute, and a drop-down for its
  event group.
- **Recent** (the bar above the timeline) lists the last 12 sound files you added, for any
  video. Click one, or press `Shift`+`1`–`9`, to place it again on the frame showing, in the
  highlighted group. `✕` takes it off the list.
- **Palette** (button at the top): load a long recording (a library file, a session of
  takes) and it shows as a spectrogram under the transport. Scroll on it to zoom, middle-drag
  or `Alt`+drag to pan. Two ways to use it:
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
  into the placed part, so the sound's own **vol** still starts at 0 dB. Beside it, **peak**
  shows how loud the pick gets with the boost and turns red when it would clip; **fit** sets
  the most boost that does not clip. Click the dB readout to go back to 0.

  **Used parts** show as an amber strip along the top of the spectrogram, so you can keep
  picking fresh ones: dim for parts used before (in any video, or since deleted), bright for
  parts on this video's timeline now. Hover the strip to see how often a part was used. A
  pick that overlaps a used part is tagged "used 2× before" or "on the timeline". **forget
  used** clears the history for that recording. The history is kept in this browser, per
  recording.

  The placed part is cut into a WAV of its own (with Auto fade on, faded where it was cut),
  so the long file never goes into sessions or the Blender export. You can load several
  sounds into the palette at once (**Load sound…** adds to it, and takes several files): each
  gets a tab above the spectrogram, and clicking a tab or pressing `Alt`+`1`–`9` swaps to it.
  Each sound keeps its own pick, zoom and boost while you swap. ✕ on a tab takes it off the
  palette (the file on disk is untouched). The palette remembers its sounds in this browser.
  Drop sound files on the palette to load them there instead of placing them.
- **Save session** (or `Ctrl+S`) writes `<video>.foleysession.zip`: every cue, sound and
  setting, to pick up later, on this or another computer, with **Load…**. You can load it
  before opening the video; the editor then asks for that video. The video itself is not in
  the file. A session is also a normal export, so Blender can import it as it is. (The
  browser also keeps an automatic draft per video, but only in that browser.)
- **Mix down a group**: press **mix** on an event group and **Save for Blender** writes all
  its sounds as one WAV, on one speaker named "<group> mix" (under the group's object). The
  mix is rendered exactly as you hear it here: timing, trims, fades, volume and pitch. Muted
  sounds are left out. It is a 32-bit float WAV, so sounds that add up past full scale are not
  clipped. Re-importing in Blender (with "Update existing") swaps the group's separate
  speakers for the mix, and turning **mix** off and saving again swaps them back. Your
  sounds stay separate in the editor and in sessions, so you can keep editing and mix again.
- **Mute a group**: press **M** on an event group to silence all its sounds at once. They are
  dimmed on the timeline, not heard here, and muted in Blender. Each sound's own **M** is
  kept apart, so unmuting the group brings back exactly what was playing before.
- **Own groups** (next to Recent): when ticked, every sound you add (a file, a Recent sound
  or a palette pick) gets a new event group of its own, named after it, instead of going into
  the highlighted group. Any one sound can also be moved into a new group of its own with
  **New group of its own…** in its group list.
- **Several sounds at once**: `Ctrl`+click sounds (on the timeline or in the Sounds list) to
  add them to the selection or take them out, `Shift`+drag a box to select every sound it touches
  (`Ctrl`+drag over empty timeline adds them to the selection), or press `Ctrl+A` for all.
  The right mouse button scrubs the timeline like the left one, and over sounds too. Drag any of them and they all move
  together, keeping their spacing (they stop at the ends of the video). A click without
  dragging selects just that one; `Esc` selects none; `Del` removes all selected.
- **Copy and paste**: select one or more sounds and press `Ctrl+C` (or `Ctrl+X` to cut), park
  on another frame and press `Ctrl+V`. The earliest lands on that frame and the others keep
  their distance from it. Copies keep their volume, pitch, trims, fades, group and notes.
- **vol** and **pitch** sliders per sound: volume from -40 to +12 dB, pitch from -24 to +24
  semitones. You hear the change straight away; click the number beside a slider to put it
  back. Pitch works like tape speed, so a higher sound is also shorter (its block on the
  timeline shrinks to match). Both go to Blender: speakers get them exactly, but a speaker
  cannot go above 100% volume, so a boost only survives as **Sequencer Strips**. Strips
  take the pitch as a retime to a whole number of frames, which is close but not exact on
  very short sounds.
- **First frame is**: set this to your render's first frame number (Blender renders usually
  start at 1) and every frame number on the page is the Blender frame.
- Play to hear the sounds over the video.
- **Save for Blender** saves `<video name>.foleyrec.zip`, the same kind of file the phone
  shares. Import it as below.
- **Every open and save dialog remembers its own folder** (in Chrome and Edge): Open video,
  Load…, adding sounds, the palette, Save session, Save cues and Save for Blender each start
  where you last used that one. Other browsers download to the usual folder instead.
- **New session** clears everything (video, cues, sounds, the palette's sounds and this
  video's draft) for a fresh start. The Recent list and your settings stay. Save the session
  first if you want to keep what is there.
- **Load…** takes a cue file, or a `.foleyrec.zip` from the phone (or one saved here earlier):
  its takes appear on the timeline alongside what you placed, so everything goes to Blender as
  one project.

What you place is remembered in the browser per video, audio included, so reopening the same
video brings it back. WAV and FLAC files start exactly on the sample; MP3 and other lossy
formats can add a few milliseconds of padding at the head.

### FoleyStudio: the editor as a desktop program

`studio/target/release/FoleyStudio.exe` does everything the page does (cues, placing sounds,
trims and fades, the palette, mixdown, sessions, Save for Blender), with the same buttons and
keys, and the same files: a session or cue file saved by either opens in the other. What is
different:

- **Fast.** The picture is decoded ahead of the playhead and kept in memory, so stepping and
  scrubbing (backwards too) show frames at once; with a scrub video (above) it is instant.
  Playback follows the sound card's clock, so sounds stay on their frames. Opening videos,
  decoding sounds, drawing the spectrogram and saving all happen in the background.
- **Any video ffmpeg can read** (HEVC, ProRes, MKV...), and the frame rate is read from the
  file instead of guessed. It needs `ffmpeg` and `ffprobe` on the PATH, or next to
  `FoleyStudio.exe`.
- **Drafts** (what is on the timeline per video, with its audio), the Recent list, the palette
  and settings are kept in `%APPDATA%\FoleyStudio` instead of the browser. Palette sounds are
  read from where they are on disk rather than copied; move one and it drops off the palette.
- Press `F1` or `?` for every keyboard shortcut. The selected sound opens an inspector in the
  Sounds list (start frame, volume, pitch, speed, fades, volume line, cutting, trim, group); the others stay one line each.
- **Hide a group.** The eye button on a group card takes that group's sounds off the timeline
  and out of the Sounds list (the header counts them as hidden). With rows set by hand, its
  row goes too when no other group that shows is on it, and the rows left close up. Only what
  you see changes: the sounds still play and go to Blender. `Ctrl+A` selects the sounds in
  sight, and hiding a group takes its sounds out of the selection; a sound added to a hidden
  group shows the group again. Remembered in the draft and in sessions.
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
- **Sizes are yours.** Drag the small grip over the timeline to make it taller or lower, and
  the one over the palette for a taller spectrogram; the picture gets what is left (some of it
  always stays). Drag the side panel's left edge to make it wider. A double-click on any of
  the three goes back to its own size. On the timeline, rows that do not all fit **scroll**:
  `Ctrl`+scroll, the bar at their right, or a middle / `Alt` drag (which also pans).
  `Alt`+scroll makes the **rows taller or lower** (16 to 120 px; also **Rows** › **Row
  height**). The strip over the rows, with the video's waveform and the cues, is low when the
  video has no sound; drag the line under it to size it (double-click: its own height again).
  These sizes are settings of the app, not of a session.
- **Pitch and speed apart.** Beside the pitch slider is a link button. Linked (the default),
  pitch and speed move together like tape, as on the page. Unlinked, each is its own: change
  the pitch and the length stays, or change the speed (25% to 400%) and the pitch stays, or
  both. The sound is then time-stretched (you see `≈` beside the speed), and that stretched
  audio is what is heard, mixed down and written into the file for Blender. The page does
  not stretch: it plays such a sound as tape, at its pitch.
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
- **Mix to WAV.** **Mix to WAV** (beside the **Sounds** heading in the side panel) writes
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
- **Undo and redo.** `Ctrl+Z` takes the last change back, `Ctrl+Y` (or `Ctrl+Shift+Z`) makes it
  again; the two arrows at the end of the Recent bar do the same, and a note over the picture
  says what was undone. Everything in the project is covered: cues, sounds (placing, moving,
  trimming, cutting, fades, volume, volume lines, pitch, speed, names, deleting, pasting), event groups, the
  timeline's rows and mix speakers, up to 200 steps back. A slider dragged or a name typed is
  one step. Undoing **Fill In–Out** brings In and Out back as well. The history starts when a
  video is opened or a session is loaded, and is not kept in files. The palette's own pick,
  zoom and boost are not part of it. While you type in a field, `Ctrl+Z` is that field's own.
- **The palette has a playhead of its own**, apart from the video's: the white line over the
  spectrogram, with its handle on the ruler below. The ▶ at the start of the palette's bar
  (or `Shift`+`Space`) plays the recording alone from there and pauses it there, while the
  video stays where it is; at the end it starts over. **Drag with the right mouse button**
  over the spectrogram (or with either button along the ruler) to slide the playhead and hear
  what it passes, at the recording's own pitch however fast you go, to find a sound by ear.
  The pick is left alone. A left click still puts the playhead there. `P` previews the pick as
  before; without a pick it plays from the playhead. This works without a video open too.
- Open files with the buttons, by dropping them on the window, or by passing them on the
  command line (`FoleyStudio.exe video.mp4 session.foleysession.zip`, or "Open with").
- Not (yet) the same as the page: pasting sound files copied in Explorer with `Ctrl+V` (drop
  them instead), and a drop counts as "on the palette" by where the pointer was last seen.

### FoleyStudio and Blender, live (with Sound Scrub)

FoleyStudio and Blender can work as one: the same frame in both, speakers in Blender that follow
your rig's bones, and the sound played where you want it.

**Set up:** nothing more than the FoleyRec add-on (1.7 or later, see "In Blender" below): the
link is part of its Sound Scrub.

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

### In Blender

Install once: drag `dist/foleyrec_import-1.7.0.zip` onto the Blender window, or use
**Edit > Preferences > Get Extensions > ⌄ > Install from Disk**. Installing a newer zip the
same way replaces the old version.

Since 1.7 the add-on includes **Sound Scrub**: if you had it installed on its own
(`sound_scrub.py` in Blender's add-ons folder), remove that copy and untick "Sound Scrub Copy"
in the add-ons list, or the two register the same things. Everything is in one sidebar tab,
**FoleyRec**: the list of imported sounds, Sound Scrub, and the FoleyStudio link. Scrub copies
and settings saved with the old Sound Scrub keep working (its names are unchanged), and
RemoteRender finds it inside the extension.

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

FoleyStudio needs Rust (stable, via [rustup](https://rustup.rs)):

```sh
cd studio
cargo build --release           # studio/target/release/FoleyStudio.exe
```

On Windows without `java` 17+ on the PATH, point `JAVA_HOME` at Android Studio's bundled JDK
first, e.g. `C:\Program Files\Android\Android Studio\jbr`.

## Tests

```sh
./gradlew testDebugUnitTest
blender --background --factory-startup --python blender_addon/tests/test_import.py
blender --background --factory-startup --python blender_addon/tests/test_sound_scrub.py -- dist/foleyrec_import-1.7.0.zip
cd studio && cargo test
```

`test_sound_scrub.py` installs the built extension into a temporary repository, enables it and
bakes a real scrub copy through it (build the zip first, as under Building).

The Blender test imports a sample export, checks the frames, and mixes the scene's audio down
to confirm the sounds are *heard* at the recorded times.
FoleyStudio's tests check the file formats against the test exports (sessions round-trip
exactly, Blender exports and mixes match docs/FORMAT.md) and drive the real app with simulated
mouse and keys: scrubbing, cues, moving and trimming sounds, selection, copy and paste, In and
Out, zoom, playback, drafts, placing palette picks, undo and redo, the palette's playhead,
the timeline's rows, and scrolling and sizing the timeline and the panels.

## Licence

The Blender add-on is GPL-3.0-or-later, as add-ons that use Blender's Python API are.
