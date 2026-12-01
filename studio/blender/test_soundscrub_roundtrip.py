"""FoleyStudio's speakers through Sound Scrub's round trip (run in a background Blender):

    blender --background --factory-startup --python test_soundscrub_roundtrip.py -- <work dir> <sound file>

1. The original: a rig "Rig" with a bone "foot.L". Saved.
2. A stand-in for its scrub copy: no rig, an empty following Rig › foot.L (as Sound Scrub makes),
   marked as a scrub copy of the original. FoleyStudio's speaker for foot.L goes on that empty.
3. Sound Scrub's Export Sounds, then Import Sounds in the original: the speaker is on the real
   bone with its sound strip, and FoleyStudio still knows it as its own (no duplicate when it
   sends again). An older import that lost the strip is repaired.
Exits non-zero on failure.
"""

import os
import sys
import traceback

import bpy


def load_sound_scrub():
    """Sound Scrub (part of the FoleyRec add-on): $FOLEYSTUDIO_SOUND_SCRUB, else the repository's."""
    import importlib.machinery
    import importlib.util
    path = os.environ.get("FOLEYSTUDIO_SOUND_SCRUB") or os.path.join(
        os.path.dirname(os.path.abspath(__file__)), "..", "..", "blender_addon", "foleyrec_import", "sound_scrub.py")
    loader = importlib.machinery.SourceFileLoader("sound_scrub", path)   # any file name
    spec = importlib.util.spec_from_file_location("sound_scrub", path, loader=loader)
    module = importlib.util.module_from_spec(spec)
    sys.modules["sound_scrub"] = module
    spec.loader.exec_module(module)
    return module


sound_scrub = load_sound_scrub()

work, sound = sys.argv[sys.argv.index("--") + 1], sys.argv[sys.argv.index("--") + 2]
original = os.path.join(work, "shot.blend")
msg = {"type": "speakers", "project": "Test", "project_id": "p1", "video_start_frame": 1, "items": [
    {"id": "t1", "name": "Step", "file": sound, "start_s": 1.0, "duration_s": 0.5, "volume": 0.5,
     "pitch": 1.0, "muted": False, "parent": None, "group_id": "g1", "color": "#F5A524"}],
    "groups": [{"id": "g1", "name": "Steps", "color": "#F5A524", "parent": {"object": "Rig", "bone": "foot.L"}}]}


def speakers():
    return [o for o in bpy.context.scene.objects if o.type == 'SPEAKER']


try:
    bpy.ops.wm.read_factory_settings(use_empty=True)
    scene = bpy.context.scene
    scene.render.fps = 24
    arm = bpy.data.armatures.new("Rig")
    rig = bpy.data.objects.new("Rig", arm)
    scene.collection.objects.link(rig)
    bpy.context.view_layer.objects.active = rig
    bpy.ops.object.mode_set(mode='EDIT')
    b = arm.edit_bones.new("foot.L")
    b.head, b.tail = (0.2, 0, 0.1), (0.2, -0.2, 0.0)
    bpy.ops.object.mode_set(mode='OBJECT')
    bpy.ops.wm.save_as_mainfile(filepath=original)

    # The scrub copy stand-in.
    bpy.ops.wm.read_factory_settings(use_empty=True)
    scene = bpy.context.scene
    scene.render.fps = 24
    scene[sound_scrub.SRC_KEY] = original
    empty = bpy.data.objects.new("foot.L empty", None)
    empty[sound_scrub.PROXY_ARM], empty[sound_scrub.PROXY_BONE] = "Rig", "foot.L"
    scene.collection.objects.link(empty)
    bpy.ops.wm.save_as_mainfile(filepath=os.path.join(work, "shot_scrub.blend"))
    n, warnings = sound_scrub.fs_apply_speakers(scene, msg)
    assert (n, warnings) == (1, []), (n, warnings)
    spk = speakers()[0]
    steps = bpy.data.objects["Steps"]
    assert spk.parent == steps, spk.parent
    assert steps.parent == empty, "the group's empty follows the bone (through its bone empty)"
    # A constraint added by hand, on the bone empty: in the original it must point at the bone.
    c = steps.constraints.new('COPY_ROTATION')
    c.target = empty
    c.influence = 0.5
    json_path, n_s, n_t, warns = sound_scrub.export_sounds(scene, original)
    assert n_s == 1, n_s

    # Back in the original.
    bpy.ops.wm.open_mainfile(filepath=original)
    scene = bpy.context.scene
    n_s, n_t, warns = sound_scrub.import_sounds(bpy.context, json_path)
    assert n_s == 1 and not warns, (n_s, warns)
    spk = speakers()[0]
    steps = bpy.data.objects["Steps"]
    assert spk.parent == steps, spk.parent
    assert (steps.parent.name, steps.parent_type, steps.parent_bone) == ("Rig", 'BONE', "foot.L"), (steps.parent, steps.parent_type, steps.parent_bone)
    con = steps.constraints[0]
    assert (con.type, con.target.name, con.subtarget, round(con.influence, 3)) == ('COPY_ROTATION', "Rig", "foot.L", 0.5), (con.type, con.target, con.subtarget, con.influence)
    assert sound_scrub.FS_ID in spk.data.keys(), "FoleyStudio's id kept on the speaker data"
    assert sound_scrub.fs_parent_of(spk) == {"object": "Steps", "bone": ""}
    # Export / Import Sounds carries the speaker's sound strip (since Sound Scrub 1.4).
    assert sound_scrub.fs_missing_strips(scene) == []
    assert spk.name == "Step"
    strip = sound_scrub.fs_sound_strip(spk)
    assert strip is not None and strip.frame_start == 25.0, strip and strip.frame_start

    # As Sound Scrub 1.3 imported it, without the strip: repaired.
    lost = speakers()[0]
    lost.animation_data.nla_tracks.remove(lost.animation_data.nla_tracks[0])
    assert sound_scrub.fs_missing_strips(scene) == [lost]
    assert sound_scrub.fs_repair_strips(scene) == 1
    spk = speakers()[0]
    assert (spk.parent.name, spk.name) == ("Steps", "Step")
    assert sound_scrub.fs_sound_strip(spk).frame_start == 25.0

    # FoleyStudio sends again (connected to the original now): the same speaker is updated.
    msg["items"][0]["start_s"] = 2.0
    n, warnings = sound_scrub.fs_apply_speakers(scene, msg)
    assert (n, warnings) == (1, []), (n, warnings)
    assert len(speakers()) == 1, [o.name for o in speakers()]
    assert sound_scrub.fs_sound_strip(speakers()[0]).frame_start == 49.0
    assert speakers()[0].parent == steps
    empties = [o for o in scene.objects if o.type == 'EMPTY' and sound_scrub.FR_GROUP in o.keys()]
    assert empties == [steps], "no second empty when FoleyStudio sends again"
    assert len(steps.constraints) == 1 and steps.parent_bone == "foot.L", "the empty is left as it was"
    print("SOUNDSCRUB ROUNDTRIP PASS")
except Exception:
    traceback.print_exc()
    print("SOUNDSCRUB ROUNDTRIP FAIL")
    sys.exit(1)
