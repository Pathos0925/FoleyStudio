# FoleyRec file formats

Two files travel between the phone and the computer:

- the **export** (phone to Blender): the recorded takes and where they go;
- the **cue file** (cue editor to phone): moments in the video to aim for.

# Export format (version 1)

An export is a zip named `<project>.foleyrec.zip`:

```
foleyrec.json          the manifest
takes/take_001.wav     one file per take: mono, 16-bit, 48 kHz
takes/take_002.wav
```

Takes from the phone are WAV (PCM), or FLAC (`takes/take_001.flac`) when the app's "Share as
FLAC" setting is on. FLAC is lossless: the samples are identical, the files about half the
size or less.

The PC editor (`tools/cue_editor`) writes the same kind of zip for sound files placed by hand.
There the files keep their own names and formats (`takes/door slam.mp3`): WAV, FLAC, MP3, Ogg,
Opus, M4A/AAC or AIFF. WAV and FLAC start exactly on the sample; lossy formats can carry a few
milliseconds of encoder padding at the head.

The same layout unpacked into a folder is equally valid.

A **session** saved by the PC editor (`<video>.foleysession.zip`) is an export with one more
file, `session.json`, holding what only the editor uses: `format: "foleyrec-session"`,
`version: 1`, `video` (`file_name`, `size`, `duration_ms`), `frame_base`, `active_group`,
`view` (the visible part of the timeline, `[start, end]` as fractions), `mixdown` (ids of the
groups marked to be mixed down), `muted_groups` (ids of the groups muted as a whole),
`hidden_groups` (FoleyStudio: ids of the groups whose sounds are hidden from the timeline and
the Sounds list; a view setting only, nothing else changes), `rows` (FoleyStudio: the timeline's rows of
sounds, a view setting only: `count`, how many there are, 0 or absent meaning as many as it
takes with each sound on the first row free; `groups`, group id to the row its sounds are on,
counted from 0, a row past the last being the last; and `none`, the row of the sounds in no
group) and
`sounds` (take id to its exact `gain_db` and `pitch_st`, `speed`, and `muted`: the sound's own mute).
`speed` (FoleyStudio) is how fast the sound plays, 0.25 to 4 (2: half as long). Absent, or
equal to `2^(pitch_st/12)`, the sound plays like tape; otherwise pitch and length are set
apart: the file is time-stretched by `2^(pitch_st/12) / speed` and played `2^(pitch_st/12)`
times faster. Such a sound is exported, like a trimmed one, as a WAV of the stretched audio
(`takes/<name>_stretch<factor×100000>.wav`, whose `pitch` and `duration_ms` describe that
file) with the original under `originals/`.
A take whose group is muted has `muted: true` in the manifest, so every reader leaves it
silent; `sounds` keeps whether the sound itself was muted, so unmuting the group restores it.
Readers of exports ignore it. A session always holds every sound separately; only the export
for Blender ("Save for Blender") contains group mixes.

A sound trimmed or faded in the PC editor is exported as a WAV of only the part that plays,
fades included (`takes/<name>_trim<in>-<out>.wav`, `takes/<name>_fade<in>-<out>.wav` or
both, with `start_ms` and `duration_ms` describing that file), so readers need nothing extra.
A session also keeps the original file under `originals/`,
and its entry in `sounds` adds `trim_in_ms` and `trim_out_ms` (milliseconds cut from the
file's head and tail, in the file's own time), `fade_in_ms` and `fade_out_ms` (linear fades
at the start and end, in played time, up to 60000 each; already applied to the exported WAV) and `original` (that file's path in the zip).

A sound cut in two in FoleyStudio is two takes of the same file, each trimmed to its part.

A sound with a **volume line** (FoleyStudio) is exported the same way, as a WAV with the line
written in (`takes/<name>_vol<key>.wav`, the key changing with the line), so readers need
nothing extra. In a session its entry in `sounds` has, beside `original`, `volume_line`: the
line's points in time order, each `[ms, volume]`: milliseconds into the original file (its own
time, like the trims) and the gain there, on top of the sound's volume (1 leaves it as it is,
0 is silence, at most 2). Before the first point the gain is the first point's, after the last
the last's. Between two points the cube root of the gain goes in a straight line (a fader's
scale: halfway from 1 to 0 is 0.125). A reader that uses `original` without knowing
`volume_line` plays the sound without its line; the take's own `file` has it.

## Manifest

```json
{
    "format": "foleyrec",
    "version": 1,
    "id": "3f9c1a2b7d4e",
    "name": "robot_walk",
    "created_at": "2026-11-28T18:04:11Z",
    "video": {
        "file_name": "robot_walk.mp4",
        "duration_ms": 10000,
        "fps": 24.0,
        "width": 1920,
        "height": 1080,
        "device_uri": ""
    },
    "takes": [
        {
            "id": "a1b2c3d4e5f6",
            "name": "Footstep L",
            "file": "takes/take_001.wav",
            "start_ms": 1000,
            "start_frame": 24,
            "duration_ms": 500,
            "offset_ms": 0,
            "sample_rate": 48000,
            "channels": 1,
            "bit_depth": 16,
            "created_at": "2026-11-28T18:05:02Z",
            "notes": "boot on gravel"
        }
    ]
}
```

### Project

| Field | Meaning |
| --- | --- |
| `format` | Always `"foleyrec"`. Readers reject anything else. |
| `version` | Format version. Readers should still try a newer one and warn. |
| `id` | Stable project id. Importers use it to recognise a re-import. |
| `name` | Project name shown in the app. |
| `created_at` | ISO 8601, UTC. |
| `cue_groups` | Optional. Cue groups imported into the project, same shape as `groups` in a cue file. Importers can ignore it. |
| `cue_view` | Optional. Which cues the app was showing: `"*"` all, `""` none, or a group id. |

### `video`

| Field | Meaning |
| --- | --- |
| `file_name` | Name of the video the takes were recorded against. The video is not in the export. |
| `duration_ms` | Length of the video. |
| `fps` | Frame rate used for `start_frame`. Detected from the file; the user can override it. |
| `width`, `height` | Display size in pixels, 0 if unknown. |
| `device_uri` | Where the video is on the phone. Always blank in exports. |

### `takes[]`

| Field | Meaning |
| --- | --- |
| `id` | Stable take id. A take's audio never changes once recorded. |
| `name`, `notes` | Free text. |
| `file` | Path of the take's audio (`.wav` or `.flac`) relative to the manifest, forward slashes. |
| `start_ms` | **Video time at which sample 0 of the audio was captured.** The source of truth. |
| `start_frame` | `start_ms` as a zero-based video frame at `video.fps`. Informational. |
| `duration_ms` | Length of the audio. |
| `offset_ms` | Manual nudge. Add it to `start_ms` when placing the sound. Positive is later. |
| `sample_rate`, `channels`, `bit_depth` | Describe the audio. Optional: the PC editor writes them only for WAV files. |
| `created_at` | ISO 8601, UTC. |
| `muted` | Optional, default false. The take was muted in the app. The Blender add-on imports it as a muted speaker. |
| `volume` | Optional. Gain set in the PC editor: 1 is as recorded, 0.5 is -6 dB, 2 is +6 dB. Speakers in Blender stop at 1. Absent means leave the volume alone. |
| `pitch` | Optional. Playback-rate factor set in the PC editor: 1 is as recorded, 2 is an octave up and half as long. Like tape speed, it changes the length too; `duration_ms` stays the length of the file. Absent means leave the pitch alone. |
| `group` | Optional. The `id` of the cue group (in `cue_groups`) this sound belongs to, or blank. The Blender add-on parents a group's speakers under one object. |
| `mixed` | Optional. Present on a **group mix**: a take the PC editor rendered from all the sounds of one group (its `id` is `mix-<group id>`). Lists the ids of the takes it was made of, which are not in the export themselves. A mix is a 32-bit float WAV (`bit_depth: 32`), so nothing in it is clipped, with each sound's timing, trims, fades, volume and pitch already applied: its own `volume` and `pitch` are 1. On re-import the Blender add-on removes the speakers of the takes a mix lists, and, when a group is no longer mixed, the speaker of its old mix. |
| `parent` | Optional. What the take's speaker follows in Blender: `{"object": "Rig", "bone": "foot.L"}` for a bone of an armature, or `{"object": "Lamp", "bone": ""}` for an object. Set in FoleyStudio on the sound or its group (a mix: on the group or mix speaker). Readers that do not attach speakers ignore it. |

## Placing a take

```
time_s  = (start_ms + offset_ms) / 1000
frame   = first_video_frame_in_scene + time_s * scene_fps
```

Place by time, not by `start_frame`, so a timeline at a different frame rate from the video
still lines up. Because `start_ms` is whole milliseconds, a result within one millisecond of a
whole frame should be snapped to that frame.

Unknown fields must be ignored, so the format can grow without breaking older readers.

### Mix speakers

FoleyStudio can route event groups to a **mix speaker**: all their sounds are mixed into one take
(`id` `bus-<speaker id>`, `name` the speaker's name, `group` blank), made like a group mix (32-bit
float WAV, timing, trims, fades, volume, volume lines and pitch applied, the speaker's own level too) and listed
in `mixed`. A group routed to a mix speaker is in that mix and not in a group mix of its own.

A session's `session.json` keeps them as `speakers`: `buses` (each `id`, `name`, `attach` (as
`parent` above, or null), `muted`, `gain_db`) and `groups` (group id to its `attach` and the `bus`
it goes to). Each entry in `sounds` may have `attach`: the sound's own choice (null: its group's).

# Live link with Blender (FoleyStudio and Sound Scrub)

FoleyStudio listens on `127.0.0.1:7837` (its Blender menu shows the port); Sound Scrub in the
FoleyRec Blender add-on (`blender_addon/foleyrec_import/sound_scrub.py`, "FOLEYSTUDIO LINK")
connects. One JSON object per
line goes each way, each with a `type`:

| From | `type` | Fields |
| --- | --- | --- |
| Blender | `hello` | `file`, `original` (a scrub copy's original), `scrub_copy`, `scene`, `fps`, `frame_start`, `frame_end` |
| Blender | `scene` | `fps`; `targets`: what a speaker can follow, `{object, bone}` (`bone` blank for an object); `speakers`: `name`, `parent` (as `targets`), `sound` (file name), `frame` (strip start), `managed` (made by FoleyStudio), `muted` |
| Blender | `frame` | `frame`, `playing` |
| Blender | `applied` | `speakers` (how many FoleyStudio speakers it has now), `warnings` |
| FoleyStudio | `hello` | `project`, `video`, `fps` |
| FoleyStudio | `frame` | `frame`: go there |
| FoleyStudio | `play`, `pause` | Blender's playback (while it plays the sound) |
| FoleyStudio | `audio` | `in_blender`: true plays the sound in Blender (scene audio on), false mutes it there |
| FoleyStudio | `speakers` | `project`, `project_id`, `video_start_frame`; `groups`: `id`, `name`, `color`, `parent` (what the group's empty follows); `items`: `id`, `name`, `group`, `group_id` (the empty it goes on), `color`, `file` (absolute path), `start_s`, `duration_s` (as heard), `volume` (at most 1; louder is in the file), `pitch`, `muted`, `parent` (the sound's own choice only), `mixed` |
| FoleyStudio | `clear` | remove FoleyStudio's speakers |

Each group has an empty in Blender, marked like the FoleyRec importer's (`foleyrec_project`,
`foleyrec_group`); a speaker goes on its own `parent` if it has one, else on its group's empty,
else (no group) on the camera. The empty is placed by `parent` when it is made and whenever that
changes; otherwise it is left as the user set it up.

Frames convert by time: Blender frame = `video_start_frame` + seconds × Blender's frame rate. A
bone is named by its armature and bone in both a file and its Sound Scrub scrub copy, where the
speaker follows the empty Sound Scrub made for that bone. The files are written to
`foleystudio/<project>/` beside the .blend (beside the original, for a scrub copy), named after
what went into them, so a changed sound or mix is a new file.

# Cue file (version 1)

Written by the cue editor (`tools/cue_editor/index.html`) as `<video name>.foleycues.json` and
imported in the app with **Import cues...**. It marks moments in a video that a sound should
hit, grouped by kind of event.

```json
{
  "format": "foleycues",
  "version": 1,
  "video": { "file_name": "robot_walk.mp4", "duration_ms": 10000, "fps": 24 },
  "groups": [
    {
      "id": "g8k2x1",
      "name": "Footsteps",
      "color": "#F5A524",
      "cues": [
        { "time_ms": 1000, "label": "" },
        { "time_ms": 2041, "label": "heavy" }
      ]
    }
  ]
}
```

| Field | Meaning |
| --- | --- |
| `format` | Always `"foleycues"`. |
| `video` | The video the cues were made against. The app warns if its length does not match. |
| `groups[].id` | Unique within the file. |
| `groups[].name` | Shown in the app's group picker, and as the label of cues that have none. |
| `groups[].color` | `#RRGGBB`, used for the group's markers. |
| `cues[].time_ms` | Video time of the event, in whole milliseconds. |
| `cues[].label` | Optional short text shown next to the marker. |

A cue placed on frame `k` is stored as `floor(k * 1000 / fps)`, the same millisecond the app
parks on for that frame, so both agree on which frame it is.
