"""Headless test for the FoleyRec Blender add-on.

    blender --background --factory-startup --python blender_addon/tests/test_import.py

Imports the shared fixture (testdata/sample_export/foleyrec.json - the same file the Android
unit tests parse) and checks where the sounds land. Exits non-zero on failure.
"""

import math
import os
import shutil
import struct
import sys
import tempfile
import traceback
import wave
import zipfile

import bpy

REPO = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
sys.path.insert(0, os.path.join(REPO, "blender_addon"))

import foleyrec_import  # noqa: E402

FIXTURE = os.path.join(REPO, "testdata", "sample_export", "foleyrec.json")


def write_wav(path, seconds, rate=48000):
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with wave.open(path, "wb") as w:
        w.setnchannels(1)
        w.setsampwidth(2)
        w.setframerate(rate)
        n = int(seconds * rate)
        w.writeframes(b"".join(struct.pack("<h", int(9000 * math.sin(i / 12.0))) for i in range(n)))


def make_export(folder):
    """An unpacked export and the equivalent zip, as the phone would produce them."""
    shutil.copy(FIXTURE, os.path.join(folder, "foleyrec.json"))
    write_wav(os.path.join(folder, "takes", "take_001.wav"), 0.5)
    write_wav(os.path.join(folder, "takes", "take_002.wav"), 1.25)
    zip_path = os.path.join(os.path.dirname(folder), "robot_walk.foleyrec.zip")
    with zipfile.ZipFile(zip_path, "w") as z:
        for rel in ("foleyrec.json", "takes/take_001.wav", "takes/take_002.wav"):
            z.write(os.path.join(folder, *rel.split("/")), rel)
    return zip_path


def speakers():
    return sorted((o for o in bpy.context.scene.objects if o.type == 'SPEAKER'), key=lambda o: o.name)


def strip_of(obj):
    return foleyrec_import._sound_strip(obj)


def close(a, b, tol=1e-4):
    return abs(a - b) <= tol


def reset():
    bpy.ops.wm.read_factory_settings(use_empty=True)
    scene = bpy.context.scene
    scene.render.fps = 24
    scene.render.fps_base = 1.0
    scene.frame_start = 1
    return scene


def test_frame_maths():
    f = foleyrec_import.frame_for
    assert f(1000, 24.0, 1) == 25.0
    assert f(4375, 24.0, 1) == 106.0
    # 41 ms is how the app parks on frame 1 at 24 fps (41.67 rounded down): snaps to the frame.
    assert f(41, 24.0, 0) == 1.0
    # A real sub-frame time stays sub-frame.
    assert close(f(4335, 24.0, 1), 1 + 4.335 * 24)
    # Different scene rate: still the same moment in time.
    assert f(1000, 30.0, 1) == 31.0


def test_which_files_count_as_takes():
    parts = foleyrec_import._take_parts
    # The phone writes WAV or FLAC; the PC editor passes on whatever sound files were placed.
    for name in ("takes/a.wav", "takes/a.FLAC", "takes/door slam.mp3", "takes/x.ogg", "takes/x.m4a", "takes/x.aiff"):
        assert parts({"file": name}) == name.split("/"), name
    # Anything else, or a path that climbs out of the export, is refused.
    for name in ("takes/a.exe", "takes/a.blend", "../a.wav", "/abs/a.wav", "C:/a.wav", "", "takes/"):
        assert parts({"file": name}) is None, name


def test_speakers_from_folder(folder):
    scene = reset()
    scene.cursor.location = (1.0, 2.0, 3.0)
    result = bpy.ops.import_scene.foleyrec(filepath=os.path.join(folder, "foleyrec.json"), frame_zero=1)
    assert result == {'FINISHED'}, result

    found = speakers()
    assert [o.name for o in found] == ["Door slam", "Footstep L"], [o.name for o in found]
    door, step = found

    s = strip_of(step)
    assert s is not None and s.type == 'SOUND'
    assert close(s.frame_start, 25.0), s.frame_start            # 1000 ms @ 24 fps, video starts at frame 1
    assert close(s.frame_end, 25.0 + 12.0), s.frame_end         # 500 ms long
    assert step.data.sound is not None
    assert os.path.basename(step.data.sound.filepath) == "take_001.wav"
    assert tuple(round(v, 4) for v in step.location) == (1.0, 2.0, 3.0)
    assert step["foleyrec_take"] == "a1b2c3d4e5f6"
    assert step["foleyrec_notes"] == "boot on gravel"

    s = strip_of(door)
    expected = 1 + (4375 - 40) * 24 / 1000.0                    # the take's -40 ms nudge is applied
    assert close(s.frame_start, expected), (s.frame_start, expected)
    assert close(s.frame_end, expected + 30.0), s.frame_end     # 1250 ms long

    names = [c.name for c in step.users_collection]
    assert names == ["FoleyRec: robot_walk"], names


def test_reimport_updates_instead_of_duplicating(folder):
    scene = reset()
    path = os.path.join(folder, "foleyrec.json")
    bpy.ops.import_scene.foleyrec(filepath=path, frame_zero=1)
    step = next(o for o in speakers() if o.name == "Footstep L")
    step.location = (9.0, 9.0, 9.0)  # the user positions the speaker in the scene

    # Second import with the video shifted to start at frame 101.
    assert bpy.ops.import_scene.foleyrec(filepath=path, frame_zero=101) == {'FINISHED'}
    assert len(speakers()) == 2, len(speakers())
    step = next(o for o in speakers() if o.name == "Footstep L")
    assert close(strip_of(step).frame_start, 125.0), strip_of(step).frame_start
    assert tuple(round(v, 4) for v in step.location) == (9.0, 9.0, 9.0), "user placement must survive"

    # With updating off, takes are added again.
    bpy.ops.import_scene.foleyrec(filepath=path, frame_zero=1, replace_existing=False)
    assert len(speakers()) == 4, len(speakers())


def test_zip_and_other_frame_rate(zip_path):
    scene = reset()
    scene.render.fps = 30
    assert bpy.ops.import_scene.foleyrec(filepath=zip_path, frame_zero=1, location='ORIGIN') == {'FINISHED'}
    extracted = zip_path[:-4]
    assert os.path.isfile(os.path.join(extracted, "takes", "take_002.wav")), "zip should unpack next to itself"
    step = next(o for o in speakers() if o.name == "Footstep L")
    s = strip_of(step)
    assert close(s.frame_start, 31.0), s.frame_start            # 1000 ms @ 30 fps
    assert close(s.frame_end, 31.0 + 15.0), s.frame_end


def test_sequencer(folder):
    scene = reset()
    path = os.path.join(folder, "foleyrec.json")
    assert bpy.ops.import_scene.foleyrec(filepath=path, frame_zero=1, target='SEQUENCER') == {'FINISHED'}
    strips = foleyrec_import._strips_of(scene.sequence_editor)
    assert sorted(s.name for s in strips) == ["Door slam", "Footstep L"]
    by_name = {s.name: s for s in strips}
    assert by_name["Footstep L"].type == 'SOUND'
    start = foleyrec_import._strip_start_frame
    assert start(by_name["Footstep L"]) == 25
    assert start(by_name["Door slam"]) == round(1 + 4335 * 24 / 1000.0)
    assert not speakers()

    bpy.ops.import_scene.foleyrec(filepath=path, frame_zero=1, target='SEQUENCER')
    assert len(foleyrec_import._strips_of(scene.sequence_editor)) == 2, "re-import must not duplicate strips"


def first_sound_after(samples, rate, channels, from_s):
    """Time of the first non-silent sample at or after `from_s`."""
    start = int(from_s * rate) * channels
    for i in range(start, len(samples)):
        if abs(samples[i]) > 200:
            return (i // channels) / rate
    return None


def test_audio_lands_at_the_recorded_time(folder, tmp):
    """End to end: mix the scene's audio down and check *when* the takes are heard."""
    scene = reset()
    scene.frame_start = 1
    scene.frame_end = 168  # 7 s
    camera = bpy.data.objects.new("Camera", bpy.data.cameras.new("Camera"))
    scene.collection.objects.link(camera)
    scene.camera = camera  # the listener; speakers go on top of it for full volume
    bpy.ops.import_scene.foleyrec(filepath=os.path.join(folder, "foleyrec.json"), frame_zero=1, location='CAMERA')

    # Blender starts each sound on a mixing-buffer boundary. The default buffer ("accuracy")
    # of 1024 samples can delay a start by up to 21 ms, which would hide what is being
    # measured here, so mix with a small one.
    out = os.path.join(tmp, "mix.wav")
    result = bpy.ops.sound.mixdown(filepath=out, container='WAV', codec='PCM', format='S16', accuracy=32)
    assert result == {'FINISHED'}, result
    with wave.open(out, "rb") as w:
        rate, channels = w.getframerate(), w.getnchannels()
        assert w.getsampwidth() == 2
        raw = w.readframes(w.getnframes())
    samples = struct.unpack("<%dh" % (len(raw) // 2), raw)

    # Take 1 starts 1.000 s into the video; take 2 at 4.375 s - 40 ms nudge = 4.335 s.
    first = first_sound_after(samples, rate, channels, 0.0)
    second = first_sound_after(samples, rate, channels, 2.0)
    assert first is not None and abs(first - 1.000) < 0.001, first
    assert second is not None and abs(second - 4.335) < 0.001, second
    # ...and take 1 has stopped by 1.5 s + a little.
    quiet = samples[int(1.6 * rate) * channels:int(1.9 * rate) * channels]
    assert max(abs(v) for v in quiet) < 200, "take 1 should be over"


def test_sidebar_list_and_click(folder):
    scene = reset()
    path = os.path.join(folder, "foleyrec.json")
    bpy.ops.import_scene.foleyrec(filepath=path, frame_zero=1)

    listed = foleyrec_import.imported_speakers(scene)
    assert [obj.name for obj, _ in listed] == ["Footstep L", "Door slam"], "listed in time order"
    assert all(strip is not None for _, strip in listed)

    # Clicking a sound selects only its speaker and parks the playhead where it starts.
    assert bpy.ops.foleyrec.select_take(name="Door slam", kind='SPEAKER') == {'FINISHED'}
    door = scene.objects["Door slam"]
    assert bpy.context.view_layer.objects.active == door
    assert [o.name for o in scene.objects if o.select_get()] == ["Door slam"]
    assert scene.frame_current == 105, scene.frame_current       # strip starts at 105.04

    # Shift-click adds to the selection.
    bpy.ops.foleyrec.select_take(name="Footstep L", kind='SPEAKER', extend=True)
    assert sorted(o.name for o in scene.objects if o.select_get()) == ["Door slam", "Footstep L"]
    assert scene.frame_current == 25

    # A speaker deleted since the panel was drawn is reported, not a crash.
    bpy.data.objects.remove(door)
    assert bpy.ops.foleyrec.select_take(name="Door slam", kind='SPEAKER') == {'CANCELLED'}
    assert [obj.name for obj, _ in foleyrec_import.imported_speakers(scene)] == ["Footstep L"]

    # Objects that did not come from FoleyRec are not listed.
    bpy.ops.object.speaker_add()
    assert len(foleyrec_import.imported_speakers(scene)) == 1

    # Sequencer strips.
    scene = reset()
    bpy.ops.import_scene.foleyrec(filepath=path, frame_zero=1, target='SEQUENCER')
    strips = foleyrec_import.imported_strips(scene)
    assert [s.name for s in strips] == ["Footstep L", "Door slam"]
    assert bpy.ops.foleyrec.select_take(name="Door slam", kind='STRIP') == {'FINISHED'}
    assert scene.sequence_editor.active_strip.name == "Door slam"
    assert [s.name for s in strips if s.select] == ["Door slam"]
    assert scene.frame_current == 105


def test_muted_takes_arrive_muted(folder, tmp):
    import json
    with open(os.path.join(folder, "foleyrec.json"), encoding="utf-8") as f:
        manifest = json.load(f)
    manifest["takes"][1]["muted"] = True  # "Door slam" was muted in the app
    muted_dir = os.path.join(tmp, "muted_export")
    shutil.copytree(folder, muted_dir)
    with open(os.path.join(muted_dir, "foleyrec.json"), "w", encoding="utf-8") as f:
        json.dump(manifest, f)
    path = os.path.join(muted_dir, "foleyrec.json")

    scene = reset()
    bpy.ops.import_scene.foleyrec(filepath=path, frame_zero=1)
    assert scene.objects["Door slam"].data.muted is True
    assert scene.objects["Footstep L"].data.muted is False

    # Un-muting in Blender sticks: a re-import re-times but does not mute it again.
    scene.objects["Door slam"].data.muted = False
    bpy.ops.import_scene.foleyrec(filepath=path, frame_zero=1)
    assert scene.objects["Door slam"].data.muted is False

    scene = reset()
    bpy.ops.import_scene.foleyrec(filepath=path, frame_zero=1, target='SEQUENCER')
    by_name = {s.name: s for s in foleyrec_import._strips_of(scene.sequence_editor)}
    assert by_name["Door slam"].mute is True and by_name["Footstep L"].mute is False


def crossing_rate(samples, rate, channels, from_s, to_s):
    """Zero crossings per second of the first channel between two times (twice the frequency)."""
    part = samples[int(from_s * rate) * channels:int(to_s * rate) * channels:channels]
    flips = sum(1 for a, b in zip(part, part[1:]) if (a < 0) != (b < 0))
    return flips / (to_s - from_s)


def test_volume_and_pitch_from_the_editor(folder, tmp):
    import json
    with open(os.path.join(folder, "foleyrec.json"), encoding="utf-8") as f:
        manifest = json.load(f)
    # Footstep L (0.5 s) an octave up at half volume; Door slam (1.25 s) boosted by 6 dB.
    manifest["takes"][0].update(volume=0.5, pitch=2.0)
    manifest["takes"][1].update(volume=2.0, pitch=1.0)
    adj_dir = os.path.join(tmp, "adjusted_export")
    shutil.copytree(folder, adj_dir)
    with open(os.path.join(adj_dir, "foleyrec.json"), "w", encoding="utf-8") as f:
        json.dump(manifest, f)
    path = os.path.join(adj_dir, "foleyrec.json")

    scene = reset()
    scene.frame_end = 168
    camera = bpy.data.objects.new("Camera", bpy.data.cameras.new("Camera"))
    scene.collection.objects.link(camera)
    scene.camera = camera
    assert bpy.ops.import_scene.foleyrec(filepath=path, frame_zero=1, location='CAMERA') == {'FINISHED'}
    step, slam = scene.objects["Footstep L"], scene.objects["Door slam"]
    assert close(step.data.volume, 0.5) and close(step.data.pitch, 2.0)
    assert close(slam.data.volume, 1.0), "speakers stop at 100%"
    assert close(strip_of(step).frame_end - strip_of(step).frame_start, 6.0), "twice as fast is half as long"

    # In the mix: the footstep is an octave higher, half as loud, and over in half the time.
    out = os.path.join(tmp, "mix_adjusted.wav")
    assert bpy.ops.sound.mixdown(filepath=out, container='WAV', codec='PCM', format='S16', accuracy=32) == {'FINISHED'}
    with wave.open(out, "rb") as w:
        rate, channels = w.getframerate(), w.getnchannels()
        raw = w.readframes(w.getnframes())
    samples = struct.unpack("<%dh" % (len(raw) // 2), raw)
    step_rate = crossing_rate(samples, rate, channels, 1.02, 1.22)
    slam_rate = crossing_rate(samples, rate, channels, 4.4, 5.4)
    assert abs(step_rate / slam_rate - 2.0) < 0.05, (step_rate, slam_rate)
    step_peak = max(abs(v) for v in samples[int(1.02 * rate) * channels:int(1.22 * rate) * channels])
    slam_peak = max(abs(v) for v in samples[int(4.4 * rate) * channels:int(5.4 * rate) * channels])
    assert abs(step_peak / slam_peak - 0.5) < 0.05, (step_peak, slam_peak)
    quiet = samples[int(1.28 * rate) * channels:int(1.5 * rate) * channels]
    assert max(abs(v) for v in quiet) < 200, "the footstep should be over after 0.25 s"

    # A phone export has no volume or pitch: re-importing it leaves Blender's settings alone.
    step.data.pitch = 1.5
    assert bpy.ops.import_scene.foleyrec(filepath=os.path.join(folder, "foleyrec.json"), frame_zero=1) == {'FINISHED'}
    assert close(step.data.pitch, 1.5) and close(step.data.volume, 0.5)
    assert close(strip_of(step).frame_end - strip_of(step).frame_start, 8.0)

    # Sequencer strips: the boost is kept, and the pitch is a retime to a whole-frame length.
    scene = reset()
    assert bpy.ops.import_scene.foleyrec(filepath=path, frame_zero=1, target='SEQUENCER') == {'FINISHED'}
    by_name = {s.name: s for s in foleyrec_import._strips_of(scene.sequence_editor)}
    assert close(by_name["Door slam"].volume, 2.0) and close(by_name["Footstep L"].volume, 0.5)
    assert by_name["Footstep L"].frame_final_duration == 6, by_name["Footstep L"].frame_final_duration
    assert by_name["Door slam"].frame_final_duration == 30
    assert foleyrec_import._strip_start_frame(by_name["Footstep L"]) == 25
    scene.frame_end = 168
    out = os.path.join(tmp, "mix_strips.wav")
    assert bpy.ops.sound.mixdown(filepath=out, container='WAV', codec='PCM', format='S16', accuracy=32) == {'FINISHED'}
    with wave.open(out, "rb") as w:
        rate, channels = w.getframerate(), w.getnchannels()
        raw = w.readframes(w.getnframes())
    samples = struct.unpack("<%dh" % (len(raw) // 2), raw)
    ratio = crossing_rate(samples, rate, channels, 1.02, 1.22) / crossing_rate(samples, rate, channels, 4.4, 5.4)
    assert abs(ratio - 2.0) < 0.05, ratio


def test_flac_takes(folder, tmp):
    """An export shared as FLAC: same sounds, same frames, heard at the same times."""
    import json
    import aud
    flac_dir = os.path.join(tmp, "flac_export")
    os.makedirs(os.path.join(flac_dir, "takes"))
    with open(os.path.join(folder, "foleyrec.json"), encoding="utf-8") as f:
        manifest = json.load(f)
    for take in manifest["takes"]:
        wav = os.path.join(folder, *take["file"].split("/"))
        take["file"] = take["file"][:-4] + ".flac"
        aud.Sound(wav).write(os.path.join(flac_dir, *take["file"].split("/")),
                             aud.RATE_48000, aud.CHANNELS_MONO, aud.FORMAT_S16, aud.CONTAINER_FLAC, aud.CODEC_FLAC)
    with open(os.path.join(flac_dir, "foleyrec.json"), "w", encoding="utf-8") as f:
        json.dump(manifest, f)
    zip_path = os.path.join(tmp, "flac.foleyrec.zip")
    with zipfile.ZipFile(zip_path, "w") as z:
        for rel in ("foleyrec.json", "takes/take_001.flac", "takes/take_002.flac"):
            z.write(os.path.join(flac_dir, *rel.split("/")), rel)

    scene = reset()
    scene.frame_end = 168
    camera = bpy.data.objects.new("Camera", bpy.data.cameras.new("Camera"))
    scene.collection.objects.link(camera)
    scene.camera = camera
    assert bpy.ops.import_scene.foleyrec(filepath=zip_path, frame_zero=1, location='CAMERA') == {'FINISHED'}
    step = scene.objects["Footstep L"]
    assert os.path.basename(step.data.sound.filepath) == "take_001.flac"
    assert close(strip_of(step).frame_start, 25.0)

    out = os.path.join(tmp, "flac_mix.wav")
    bpy.ops.sound.mixdown(filepath=out, container='WAV', codec='PCM', format='S16', accuracy=32)
    with wave.open(out, "rb") as w:
        rate, channels = w.getframerate(), w.getnchannels()
        raw = w.readframes(w.getnframes())
    samples = struct.unpack("<%dh" % (len(raw) // 2), raw)
    first = first_sound_after(samples, rate, channels, 0.0)
    second = first_sound_after(samples, rate, channels, 2.0)
    assert first is not None and abs(first - 1.000) < 0.001, first
    assert second is not None and abs(second - 4.335) < 0.001, second


def test_event_groups_become_parents(folder, tmp):
    import json
    with open(os.path.join(folder, "foleyrec.json"), encoding="utf-8") as f:
        manifest = json.load(f)
    manifest["cue_groups"] = [
        {"id": "g1", "name": "Footsteps", "color": "#F5A524", "cues": [{"time_ms": 1000, "label": ""}]},
        {"id": "g2", "name": "Doors", "color": "#3DD6C3", "cues": []},
    ]
    manifest["takes"][0]["group"] = "g1"       # Footstep L belongs to Footsteps
    manifest["takes"][1]["group"] = "gone"     # Door slam names a group that is not in the file
    group_dir = os.path.join(tmp, "group_export")
    shutil.copytree(folder, group_dir)
    path = os.path.join(group_dir, "foleyrec.json")

    def save():
        with open(path, "w", encoding="utf-8") as f:
            json.dump(manifest, f)

    save()
    scene = reset()
    scene.cursor.location = (1.0, 2.0, 3.0)
    assert bpy.ops.import_scene.foleyrec(filepath=path, frame_zero=1) == {'FINISHED'}
    bpy.context.view_layer.update()

    group = scene.objects["Footsteps"]
    step = scene.objects["Footstep L"]
    door = scene.objects["Door slam"]
    assert group.type == 'EMPTY' and group["foleyrec_group"] == "g1"
    assert "Doors" not in scene.objects, "a group with no sounds gets no object"
    assert step.parent == group and door.parent is None, "unknown group -> left on its own"
    assert tuple(round(v, 4) for v in step.matrix_world.translation) == (1.0, 2.0, 3.0)
    assert tuple(round(v, 3) for v in group.color[:3]) == (0.961, 0.647, 0.141)
    assert [c.name for c in group.users_collection] == ["FoleyRec: robot_walk"]

    # Each speaker is still its own sound with its own strip - nothing was mixed together.
    assert close(strip_of(step).frame_start, 25.0)
    assert os.path.basename(step.data.sound.filepath) == "take_001.wav"

    # Moving the group moves its speakers; a speaker can also be placed within the group.
    group.location = (10.0, 0.0, 0.0)
    step.location = (0.0, 5.0, 0.0)
    bpy.context.view_layer.update()
    assert tuple(round(v, 4) for v in step.matrix_world.translation) == (10.0, 5.0, 0.0)

    # The panel lists the group first, then what has no group.
    arranged = foleyrec_import.grouped_speakers(scene)
    assert [(p.name if p else None, [o.name for o, _ in members]) for p, members in arranged] == \
        [("Footsteps", ["Footstep L"]), (None, ["Door slam"])]
    assert bpy.ops.foleyrec.select_take(name="Footsteps", kind='GROUP') == {'FINISHED'}
    assert bpy.context.view_layer.objects.active == group

    # Re-import: nothing duplicated, placements kept, a renamed group is renamed.
    manifest["cue_groups"][0]["name"] = "Steps"
    save()
    bpy.ops.import_scene.foleyrec(filepath=path, frame_zero=1)
    bpy.context.view_layer.update()
    assert len([o for o in scene.objects if o.type == 'EMPTY']) == 1
    assert group.name == "Steps"
    assert tuple(round(v, 4) for v in step.location) == (0.0, 5.0, 0.0)
    assert tuple(round(v, 4) for v in group.location) == (10.0, 0.0, 0.0)

    # Moved to another group in the app: it goes under that group's object.
    manifest["takes"][0]["group"] = "g2"
    save()
    bpy.ops.import_scene.foleyrec(filepath=path, frame_zero=1)
    bpy.context.view_layer.update()
    doors = scene.objects["Doors"]
    assert step.parent == doors and tuple(round(v, 4) for v in step.location) == (0.0, 0.0, 0.0)

    # Taken out of its group: freed, and it stays where it was.
    where = tuple(round(v, 4) for v in step.matrix_world.translation)
    manifest["takes"][0]["group"] = ""
    save()
    bpy.ops.import_scene.foleyrec(filepath=path, frame_zero=1)
    bpy.context.view_layer.update()
    assert step.parent is None and "foleyrec_group" not in step.keys()
    assert tuple(round(v, 4) for v in step.matrix_world.translation) == where

    # Grouping can be switched off.
    manifest["takes"][0]["group"] = "g1"
    save()
    scene = reset()
    bpy.ops.import_scene.foleyrec(filepath=path, frame_zero=1, group_by_event=False)
    assert not [o for o in scene.objects if o.type == 'EMPTY']
    assert scene.objects["Footstep L"].parent is None


def write_float_wav(path, seconds, rate=48000, channels=2):
    """A 32-bit float WAV, as the PC editor writes a group mix."""
    n = int(seconds * rate)
    data = b"".join(struct.pack("<f", 0.3 * math.sin(i / 12.0)) * channels for i in range(n))
    header = (b"RIFF" + struct.pack("<I", 36 + len(data)) + b"WAVE" + b"fmt " +
              struct.pack("<IHHIIHH", 16, 3, channels, rate, rate * channels * 4, channels * 4, 32) +
              b"data" + struct.pack("<I", len(data)))
    with open(path, "wb") as f:
        f.write(header + data)


def test_group_mixdown(folder, tmp):
    """A group mixed down in the PC editor replaces its speakers with one, and back again."""
    import json
    with open(os.path.join(folder, "foleyrec.json"), encoding="utf-8") as f:
        separate = json.load(f)
    separate["cue_groups"] = [{"id": "g1", "name": "Footsteps", "color": "#F5A524", "cues": []}]
    for take in separate["takes"]:
        take["group"] = "g1"
    ids = [t["id"] for t in separate["takes"]]
    mix_dir = os.path.join(tmp, "mix_export")
    shutil.copytree(folder, mix_dir)
    write_float_wav(os.path.join(mix_dir, "takes", "Footsteps_mix_0badf00d.wav"), 4.6)
    mixed = dict(separate, takes=[{
        "id": "mix-g1", "name": "Footsteps mix", "file": "takes/Footsteps_mix_0badf00d.wav",
        "start_ms": 1000, "start_frame": 24, "duration_ms": 4583, "offset_ms": 0,
        "created_at": "2026-11-29T00:00:00Z", "notes": "Mix of 2 sounds", "muted": False,
        "volume": 1, "pitch": 1, "group": "g1", "mixed": ids,
        "sample_rate": 48000, "channels": 2, "bit_depth": 32,
    }])
    path = os.path.join(mix_dir, "foleyrec.json")

    def save(manifest):
        with open(path, "w", encoding="utf-8") as f:
            json.dump(manifest, f)

    scene = reset()
    save(separate)
    bpy.ops.import_scene.foleyrec(filepath=path, frame_zero=1)
    assert sorted(o.name for o in speakers()) == ["Door slam", "Footstep L"]

    # Mixed down: the group's two speakers give way to one, under the same group object.
    save(mixed)
    assert bpy.ops.import_scene.foleyrec(filepath=path, frame_zero=1) == {'FINISHED'}
    assert [o.name for o in speakers()] == ["Footsteps mix"], [o.name for o in speakers()]
    mix = speakers()[0]
    assert mix.parent == scene.objects["Footsteps"]
    assert mix["foleyrec_mixed"] == ",".join(ids)
    assert close(strip_of(mix).frame_start, 25.0)
    assert not [s for s in bpy.data.speakers if s.users == 0], "removed speakers leave no data behind"

    # Importing the same mix again changes nothing.
    bpy.ops.import_scene.foleyrec(filepath=path, frame_zero=1)
    assert [o.name for o in speakers()] == ["Footsteps mix"]

    # Split up again in the editor: the separate speakers come back and the mix goes.
    save(separate)
    bpy.ops.import_scene.foleyrec(filepath=path, frame_zero=1)
    assert sorted(o.name for o in speakers()) == ["Door slam", "Footstep L"]

    # With updating off, nothing is removed.
    save(mixed)
    bpy.ops.import_scene.foleyrec(filepath=path, frame_zero=1, replace_existing=False)
    assert sorted(o.name for o in speakers()) == ["Door slam", "Footstep L", "Footsteps mix"]

    # The float WAV of a mix plays: mix the scene down and listen for it at 1.0 s.
    scene = reset()
    scene.frame_start, scene.frame_end = 1, 72
    bpy.ops.import_scene.foleyrec(filepath=path, frame_zero=1, target='SEQUENCER')
    out = os.path.join(tmp, "mix_check.wav")
    assert bpy.ops.sound.mixdown(filepath=out, container='WAV', codec='PCM', format='S16', accuracy=32) == {'FINISHED'}
    with wave.open(out, "rb") as w:
        rate, channels = w.getframerate(), w.getnchannels()
        raw = w.readframes(w.getnframes())
    samples = struct.unpack("<%dh" % (len(raw) // 2), raw)
    heard = first_sound_after(samples, rate, channels, 0.0)
    assert heard is not None and abs(heard - 1.0) < 0.002, heard


def test_rejects_foreign_files(tmp):
    reset()
    bogus = os.path.join(tmp, "other.json")
    with open(bogus, "w") as f:
        f.write('{"hello": "world"}')
    try:
        result = bpy.ops.import_scene.foleyrec(filepath=bogus)
    except RuntimeError:  # an ERROR report raises when called from Python
        result = {'CANCELLED'}
    assert result == {'CANCELLED'}
    assert not speakers()


def main():
    foleyrec_import.register()
    tmp = tempfile.mkdtemp(prefix="foleyrec_test_")
    try:
        folder = os.path.join(tmp, "export")
        os.makedirs(folder)
        zip_path = make_export(folder)

        test_frame_maths()
        test_which_files_count_as_takes()
        test_speakers_from_folder(folder)
        test_reimport_updates_instead_of_duplicating(folder)
        test_zip_and_other_frame_rate(zip_path)
        test_sequencer(folder)
        test_audio_lands_at_the_recorded_time(folder, tmp)
        test_sidebar_list_and_click(folder)
        test_muted_takes_arrive_muted(folder, tmp)
        test_volume_and_pitch_from_the_editor(folder, tmp)
        test_flac_takes(folder, tmp)
        test_event_groups_become_parents(folder, tmp)
        test_group_mixdown(folder, tmp)
        test_rejects_foreign_files(tmp)
        print("FOLEYREC TESTS PASSED (Blender %s)" % bpy.app.version_string)
    finally:
        shutil.rmtree(tmp, ignore_errors=True)
        foleyrec_import.unregister()


if __name__ == "__main__":
    try:
        main()
    except Exception:
        traceback.print_exc()
        sys.exit(1)
