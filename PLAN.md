# FoleyRec plan

Record foley on a phone while watching the footage, then drop every sound into Blender at the
frame it was performed against.

## The workflow this is built for

1. Render a preview from Blender and copy the video to the phone.
2. In FoleyRec: **Load video**, scroll to the moment that needs a sound.
3. Press **record**. The video plays from that spot; perform the sound; press stop.
   The take is saved with the exact video time it started at.
4. Repeat. Play takes back over the video, nudge, rename, delete, redo.
5. **Share** the project. That sends one `.foleyrec.zip` to the computer.
6. In Blender: **File > Import > FoleyRec**. Each take becomes a Speaker whose sound starts on
   the right frame.

## Parts

| Part | Where | What |
| --- | --- | --- |
| Android app | `app/` | Kotlin, Jetpack Compose, Media3 ExoPlayer, `AudioRecord` to WAV |
| Blender add-on | `blender_addon/foleyrec_import/` | Extension for Blender 4.2+ (developed on 5.2) |
| Scrub video maker | `tools/make_scrub_video.py` | Frames folder or video in, all-keyframe MP4 out (needs ffmpeg) |
| Editor for the computer | `tools/cue_editor/index.html` | One self-contained web page: mark moments in the video, place sound files on the timeline, save for Blender |
| File formats | `docs/FORMAT.md` | Export (`foleyrec.json` + `takes/*.wav`, zipped) and cue file (`.foleycues.json`) |
| Shared fixture | `testdata/sample_export/` | One manifest read by both the Kotlin and the Blender tests |

## Decisions and why

**Time is the source of truth, frames are a label.** Each take stores `start_ms` (video time
of its first sample). Frame numbers are derived from it. Blender places sounds by time, so a
scene at a different frame rate than the video still lines up.

**How a take gets an accurate start time.** Pressing record does not just start two things at
once and hope:

1. the microphone opens and starts capturing *before* the video moves, so the head of the
   sound is never clipped while the player spins up;
2. the video is told to play;
3. once it is rolling, the app samples the player's real clock against the system clock and
   works back to the instant the start position was truly on screen (this removes the
   player's output latency, which a simple "play was pressed" timestamp would bake in);
4. that instant is converted to an audio sample index using the audio hardware's own capture
   timestamps (removing input-buffer latency);
5. on stop, everything before that sample is trimmed away. Sample 0 of the WAV is the video
   at `start_ms`.

What is left is hardware latency the OS does not report, which is constant per phone. There
is a "nudge for new takes" setting to cancel it, and a per-take nudge (`offset_ms`).

**WAV, mono, 48 kHz, 16-bit.** Lossless, sample-accurate, loads everywhere, and the files are
small enough (about 5.5 MB per minute) that compression is not worth the sync risk.

**FLAC only on the way out.** Recordings stay WAV on the phone and are converted when shared,
using Android's own FLAC encoder. A conversion problem can therefore never cost a recording,
and nothing about recording or sync changes. The encoder streams, so it cannot write the
file's length or checksum into its header; the app fills those in afterwards.

**Parked on whole frames.** Pausing, stepping and releasing the scrub bar always land on an
exact frame, so the frame number shown is the frame on screen and takes start on frame
boundaries.

**The video is referenced, not copied**, when Android allows lasting access (anything chosen
through the file picker). A video handed over by "Open with"/"Share" only comes with one-shot
access, so that one is copied into the project.

**An event group is a parent, not a mix.** A Blender speaker holds one sound, so making a
group literally one speaker would mean mixing its takes into one file and losing the ability
to re-time a single snippet. Instead each take stays its own speaker and the group is an Empty
they are parented to: the group can be placed in the scene as one thing, and every sound is
still editable.

**Instant scrubbing is a property of the file, not the player.** Rather than decode tricks,
the fix is a video where every frame is a keyframe. For renders that already exist as frames
this is one ffmpeg pass on the computer; building it on the phone at import time is possible
later.

**Speakers by default in Blender**, because that is what was asked for and they are positional.
Sound strips in the Video Sequencer are offered as an alternative. Re-importing an updated
export re-times the existing speakers and leaves wherever you moved them alone.

## Status

Done
- [x] Projects: load video, list, rename, delete, relink a moved video
- [x] Scrubbing: drag timeline, frame and second stepping, exact-frame parking
- [x] Recording with the sync procedure above, level meter, optional countdown
- [x] Takes: list, play over the video, rename, notes, nudge, delete
- [x] Hear all takes mixed over the video during playback
- [x] Export zip: share sheet or save to a folder
- [x] Blender add-on: speakers or sequencer strips, update-in-place, pack into .blend
- [x] Blender sidebar panel listing imported sounds: click to select and jump, play, mute
- [x] Mute and solo per take in the app; muted takes arrive muted in Blender
- [x] Placing sound files by hand in the PC editor: drag on the timeline, type a frame,
      groups, mute, preview over the video; saves the same zip the phone shares, and can load
      a phone export to combine both into one project
- [x] Scrub video maker: every frame a keyframe, so stepping is immediate in both directions
- [x] Takes belong to event groups; Blender gathers each group's speakers under one parent
      object while keeping every take its own editable speaker
- [x] Plain sound recorder tab: record, list, play with scrub bar, rename, share, save, delete
- [x] FLAC as a sharing format for takes and recordings; Blender add-on reads FLAC takes
- [x] Cue editor for the computer: event groups, frame-accurate markers, waveform, save/load
- [x] Cues in the app: import, group picker, scrolling lane under the picture, 3-2-1 ring,
      jump to just before the previous / next cue
- [x] Tests: timecode / WAV / manifest (JVM), add-on import and audio mixdown timing (Blender)

Next, roughly in order of value
- [ ] Build the scrub copy on the phone at import, for videos that never touch the computer
- [ ] Recorder: keep recording with the screen off / in the background, pause and resume
- [ ] Add and move cues on the phone itself (today they come from the cue editor)
- [ ] Turn Blender timeline markers into a cue file from the add-on
- [ ] Latency calibration helper: play a click, record it, measure the offset, set the nudge
- [ ] Zoomable timeline with take waveforms (long videos get coarse on a phone-wide bar)
- [ ] Hear existing takes in headphones while recording a new one
- [ ] Trim the head/tail of a take in the app
- [ ] Loop a region and record several passes, keep the best
- [ ] Stereo and external (USB) microphone options
- [ ] Send straight to the computer over Wi-Fi; add-on watches a folder and auto-imports
- [ ] Release signing and an icon pass

## What has been verified

On a Pixel 6a (Android 16), driven over adb with test videos that have the frame number
burned into the picture and a click on every second in the sound:

- **Frame accuracy.** After stepping, scrubbing, pausing, rotating the phone and returning
  from the background, the frame number shown matches the frame on screen.
- **Sync, phone only.** Recording the video's own clicks through the speaker and microphone,
  each click landed in the take within about 1 ms of its true position in the video.
- **Sync, whole pipeline.** That take, exported, imported into Blender 5.2 and mixed down,
  put the clicks within about 2 ms of where they are in the video.
- Silent 30 fps 1080p footage (the usual Blender render) loads, steps and records correctly.
- First-run microphone permission, landscape layout, settings, take preview, export.

- Recorder and FLAC: sounds recorded in the recorder tab play back and share; a recording
  shared as FLAC decodes (with ffmpeg) to exactly the WAV's samples, with the right length and
  checksum in its header; a project exported as FLAC imports into Blender 5.2.
- Cues: a file saved by the cue editor imports through the phone's file picker; the lane,
  countdown ring, group picker and cue-jump buttons work in portrait and landscape; mute and
  solo are shown and saved. The cue editor itself was driven through headless Chrome.

Cue marker timing against the picture is an estimate (the markers are drawn 35 ms ahead to
cover display delay). Screenshots could not pin it down more tightly than a few tens of ms.

Not measured: how the *picture* lines up with the sound on the phone's display (the test above
is sound against sound), and other phones. Display pipelines typically add one or two
frames; the "nudge for new takes" setting exists for that.

## Known limits

- Blender starts every sound on an audio-buffer boundary. With the default mixdown
  "accuracy" of 1024 samples a sound can begin up to 21 ms late. Lower it in the mixdown
  options when sync is critical. (Measured in `blender_addon/tests/test_import.py`.)
- Variable-frame-rate phone footage has no fixed frame grid. Times stay correct; frame
  numbers are approximate. Blender renders are constant-rate, so this does not affect them.
- Recording stops when the video reaches its end.
