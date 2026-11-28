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
| `group` | Optional. The `id` of the cue group (in `cue_groups`) this sound belongs to, or blank. The Blender add-on parents a group's speakers under one object. |

## Placing a take

```
time_s  = (start_ms + offset_ms) / 1000
frame   = first_video_frame_in_scene + time_s * scene_fps
```

Place by time, not by `start_frame`, so a timeline at a different frame rate from the video
still lines up. Because `start_ms` is whole milliseconds, a result within one millisecond of a
whole frame should be snapped to that frame.

Unknown fields must be ignored, so the format can grow without breaking older readers.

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
