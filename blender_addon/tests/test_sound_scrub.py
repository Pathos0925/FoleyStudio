"""Headless test of Sound Scrub as part of the FoleyRec extension.

    blender --background --factory-startup --python blender_addon/tests/test_sound_scrub.py -- <extension zip>

Installs the built extension into a temporary extensions repository, enables it, and checks:
- FoleyRec and Sound Scrub both register, with their panels in the one FoleyRec sidebar tab;
- a real scrub copy bakes (its background Blender runs sound_scrub.py from inside the extension
  folder as a script), with an empty following the bone named in "Bone Empties";
- the FoleyStudio link is there.
Exits non-zero on failure.
"""

import os
import shutil
import sys
import tempfile
import time
import traceback
import zipfile

import addon_utils
import bpy

zip_path = sys.argv[sys.argv.index("--") + 1]
work = tempfile.mkdtemp(prefix="foleyrec_scrub_test_")


def check(cond, what):
    if not cond:
        raise AssertionError(what)
    print("  ok:", what)


try:
    # The extension, installed into a repository of our own.
    repo_dir = os.path.join(work, "repo")
    with zipfile.ZipFile(zip_path) as z:
        z.extractall(os.path.join(repo_dir, "foleyrec_import"))
    bpy.ops.preferences.extension_repo_add(name="foleyrec_test", type='LOCAL', custom_directory=repo_dir,
                                           use_custom_directory=True)
    repo = next(r for r in bpy.context.preferences.extensions.repos if r.name == "foleyrec_test")
    module_name = "bl_ext.%s.foleyrec_import" % repo.module
    addon_utils.enable(module_name, default_set=True, handle_error=None)
    ext = sys.modules[module_name]
    ss = sys.modules[module_name + ".sound_scrub"]
    check(os.path.dirname(ss.__file__) == os.path.join(repo_dir, "foleyrec_import"), "Sound Scrub runs from the extension")
    check(hasattr(bpy.types, "VIEW3D_PT_foleyrec") and hasattr(bpy.types, "SSC_PT_panel") and hasattr(bpy.types, "FSL_PT_panel"),
          "FoleyRec, Sound Scrub and FoleyStudio panels registered")
    check(bpy.types.SSC_PT_panel.bl_category == "FoleyRec" == bpy.types.VIEW3D_PT_foleyrec.bl_category, "one sidebar tab")
    check(hasattr(bpy.ops.import_scene, "foleyrec") and hasattr(bpy.ops.sound_scrub, "create") and hasattr(bpy.ops.foleystudio, "connect"),
          "import, scrub copy and FoleyStudio operators")

    # A scene to bake: a rig with a "head" bone that turns, and a mesh it deforms.
    scene = bpy.context.scene
    for o in list(scene.objects):
        bpy.data.objects.remove(o)
    scene.frame_start, scene.frame_end = 1, 12
    arm = bpy.data.armatures.new("Rig")
    rig = bpy.data.objects.new("Rig", arm)
    scene.collection.objects.link(rig)
    bpy.context.view_layer.objects.active = rig
    bpy.ops.object.mode_set(mode='EDIT')
    bone = arm.edit_bones.new("head")
    bone.head, bone.tail = (0, 0, 0), (0, 0, 1)
    bpy.ops.object.mode_set(mode='OBJECT')
    pb = rig.pose.bones["head"]
    pb.rotation_mode = 'XYZ'
    pb.rotation_euler = (0, 0, 0)
    pb.keyframe_insert("rotation_euler", frame=1)
    pb.rotation_euler = (0, 1.2, 0)
    pb.keyframe_insert("rotation_euler", frame=12)
    bpy.ops.mesh.primitive_cube_add(size=0.5, location=(0, 0, 0.75))
    cube = bpy.context.active_object
    vg = cube.vertex_groups.new(name="head")
    vg.add([v.index for v in cube.data.vertices], 1.0, 'REPLACE')
    cube.modifiers.new("Armature", 'ARMATURE').object = rig
    # Two groups' empties, as FoleyStudio makes them, each with a speaker under it: one parented to
    # the bone, one following it by a constraint. In the scrub copy the speakers must still move so.
    def group_empty(name, gid):
        e = bpy.data.objects.new(name, None)
        e[ss.FR_PROJECT], e[ss.FR_GROUP] = "p1", gid
        scene.collection.objects.link(e)
        spk = bpy.data.objects.new(name + " speaker", bpy.data.speakers.new(name + " speaker"))
        scene.collection.objects.link(spk)
        spk.parent = e
        spk.location = (0.0, 0.0, 0.3)
        return e, spk
    on_bone, spk_bone = group_empty("On bone", "g1")
    on_bone.parent, on_bone.parent_type, on_bone.parent_bone = rig, 'BONE', "head"
    tracking, spk_track = group_empty("Tracking", "g2")
    con = tracking.constraints.new('CHILD_OF')
    con.target, con.subtarget = rig, "head"
    con.inverse_matrix.identity()
    where = {}
    for f in (1, 12):
        scene.frame_set(f)
        bpy.context.view_layer.update()
        where[f] = {o.name: o.matrix_world.translation.copy() for o in (spk_bone, spk_track)}
    check((where[1]["On bone speaker"] - where[12]["On bone speaker"]).length > 0.1, "the speakers move with the bone in the original")
    scene.frame_set(1)
    original = os.path.join(work, "shot.blend")
    bpy.ops.wm.save_as_mainfile(filepath=original)

    # Bake it (in a background Blender started from the extension's own file).
    bpy.context.scene.sound_scrub.bone_patterns = "head"
    result = bpy.ops.sound_scrub.create()
    check(result == {'FINISHED'}, "bake started")
    proc = ss._job["proc"]
    t0 = time.time()
    while proc.poll() is None and time.time() - t0 < 300:
        time.sleep(0.5)
    ss._poll_job()
    last = ss._job["last"] or {}
    if last.get("state") != "done" and ss._job.get("log"):
        print(open(ss._job["log"], encoding="utf-8", errors="replace").read()[-3000:])
    check(last.get("state") == "done", "scrub copy baked: %s" % last.get("msg"))
    scrub = ss.scrub_path_for(original)
    check(os.path.isfile(scrub), "scrub copy saved beside the original")

    bpy.ops.wm.open_mainfile(filepath=scrub)
    scene = bpy.context.scene
    check(ss.is_scrub_copy(scene), "it knows it is a scrub copy")
    proxies = [o for o in scene.objects if ss.PROXY_ARM in o.keys()]
    check([(o[ss.PROXY_ARM], o[ss.PROXY_BONE]) for o in proxies] == [("Rig", "head")], "an empty follows Rig › head")
    check({"object": "Rig", "bone": "head"} in ss.fs_targets(scene), "the link offers Rig › head to follow")
    for f in (1, 12):
        scene.frame_set(f)
        bpy.context.view_layer.update()
        for name, want in where[f].items():
            got = scene.objects[name].matrix_world.translation
            check((got - want).length < 1e-3, "%s at frame %d in the scrub copy: %s (original %s)" % (name, f, tuple(round(v, 3) for v in got), tuple(round(v, 3) for v in want)))
    # ---- A speaker whose sound changes plays the new sound (live link, and FoleyRec's re-import).
    import array
    import json
    import math
    import struct
    import wave

    def tone(name, at_s, total=3.0):
        path = os.path.join(work, name)
        with wave.open(path, "wb") as w:
            w.setnchannels(1)
            w.setsampwidth(2)
            w.setframerate(48000)
            a = array.array('h', [0]) * int(total * 48000)
            for i in range(int(at_s * 48000), int((at_s + 0.3) * 48000)):
                a[i] = int(12000 * math.sin(i * 0.06))
            w.writeframes(a.tobytes())
        return path

    def heard():
        out = os.path.join(work, "heard.wav")
        bpy.ops.sound.mixdown(filepath=out, container='WAV', codec='PCM', format='S16', mixrate=48000, accuracy=1024)
        b = open(out, 'rb').read()
        i = b.find(b'data')
        a = array.array('h')
        a.frombytes(b[i + 8:i + 8 + struct.unpack('<I', b[i + 4:i + 8])[0]])
        return [round(k / 48000, 1) for k in range(0, len(a) // 2, 4800) if max(abs(x) for x in a[k * 2:(k + 4800) * 2]) > 1000][:1]

    bpy.ops.wm.read_homefile(use_empty=False)   # (keeps the add-on, unlike factory settings)
    scene = bpy.context.scene
    scene.render.fps, scene.frame_start, scene.frame_end, scene.use_audio = 60, 1, 300, True
    a_wav, b_wav = tone("a.wav", 0.5), tone("b.wav", 2.0)

    def send(path):
        ss.fs_apply_speakers(scene, {"type": "speakers", "project": "T", "project_id": "p", "video_start_frame": 1,
                                     "groups": [{"id": "g", "name": "PIV", "color": "#F5A524", "parent": None}],
                                     "items": [{"id": "mix-g", "name": "PIV mix", "group_id": "g", "file": path, "start_s": 0.0,
                                                "duration_s": 3.0, "volume": 1, "pitch": 1, "muted": False, "parent": None}]})
        spk = next(o for o in scene.objects if o.type == 'SPEAKER')
        spk.data.attenuation = 0.0   # what is heard, not how far it is from the camera
        return spk
    send(a_wav)
    check(heard() == [0.5], "the live mix speaker plays")
    spk = send(b_wav)
    check(heard() == [2.0], "after a new mix it plays the new one")
    check(spk.parent.name == "PIV" and len([o for o in scene.objects if o.type == 'SPEAKER']) == 1, "still one speaker, on the group's empty")

    for o in [o for o in scene.objects if o.type in ('SPEAKER', 'EMPTY')]:
        bpy.data.objects.remove(o)

    def export(name, wav):
        folder = os.path.join(work, name)
        os.makedirs(os.path.join(folder, "takes"), exist_ok=True)
        shutil.copy(wav, os.path.join(folder, "takes", os.path.basename(wav)))
        manifest = {"format": "foleyrec", "version": 1, "id": "proj1", "name": "shot", "created_at": "2026-11-30T00:00:00Z",
                    "video": {"file_name": "v.mp4", "duration_ms": 5000, "fps": 60, "width": 0, "height": 0, "device_uri": ""},
                    "takes": [{"id": "take1", "name": "Step", "file": "takes/" + os.path.basename(wav), "start_ms": 0, "start_frame": 0,
                               "duration_ms": 3000, "offset_ms": 0, "created_at": "2026-11-30T00:00:00Z", "notes": ""}]}
        with open(os.path.join(folder, "foleyrec.json"), "w") as f:
            json.dump(manifest, f)
        return os.path.join(folder, "foleyrec.json")
    bpy.ops.import_scene.foleyrec(filepath=export("first", a_wav), frame_zero=1, location='CAMERA')
    for o in scene.objects:
        if o.type == 'SPEAKER':
            o.data.attenuation = 0.0
    check(heard() == [0.5], "an imported take plays")
    bpy.ops.import_scene.foleyrec(filepath=export("second", b_wav), frame_zero=1, location='CAMERA', replace_existing=True)
    check(len([o for o in scene.objects if o.type == 'SPEAKER']) == 1, "re-import updates the speaker")
    check(heard() == [2.0], "re-imported with a changed file, it plays the new file")

    print("SOUND SCRUB EXTENSION TESTS PASSED (Blender %s)" % bpy.app.version_string)
except Exception:
    traceback.print_exc()
    print("SOUND SCRUB EXTENSION TESTS FAILED")
    sys.exit(1)
finally:
    shutil.rmtree(work, ignore_errors=True)
