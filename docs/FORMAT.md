# FoleyRec export format (version 1)

An export is a zip named `<project>.foleyrec.zip`:

```
foleyrec.json          the manifest
takes/take_001.wav     one WAV per take: PCM, mono, 16-bit, 48 kHz
takes/take_002.wav
```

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
| `file` | WAV path relative to the manifest, forward slashes. |
| `start_ms` | **Video time at which sample 0 of the WAV was captured.** The source of truth. |
| `start_frame` | `start_ms` as a zero-based video frame at `video.fps`: `round(start_ms * fps / 1000)`. Informational. |
| `duration_ms` | Length of the WAV. |
| `offset_ms` | Manual nudge. Add it to `start_ms` when placing the sound. Positive is later. |
| `sample_rate`, `channels`, `bit_depth` | Describe the WAV. |
| `created_at` | ISO 8601, UTC. |

## Placing a take

```
time_s  = (start_ms + offset_ms) / 1000
frame   = first_video_frame_in_scene + time_s * scene_fps
```

Place by time, not by `start_frame`, so a timeline at a different frame rate from the video
still lines up. Because `start_ms` is whole milliseconds, a result within one millisecond of a
whole frame should be snapped to that frame.

Unknown fields must be ignored, so the format can grow without breaking older readers.
