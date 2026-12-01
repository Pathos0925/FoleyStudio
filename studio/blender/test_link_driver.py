"""Drives Sound Scrub's FoleyStudio link in a background Blender, for studio's link test.

    blender --background --factory-startup --python test_link_driver.py -- <port> <work dir>

Builds a scene with a rig ("Rig": head, foot.L) and, like a Sound Scrub scrub copy, an empty
standing in for a bone of a rig that is not there ("OtherRig" › hand.R). Connects to FoleyStudio
and runs the link's tick, as Blender's timer would. Commands from the test arrive as files in
the work dir ("goto" holds a frame number); the scene's state is written to state.json.
"""

import json
import os
import sys
import time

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


ss = load_sound_scrub()

port, work = int(sys.argv[sys.argv.index("--") + 1]), sys.argv[sys.argv.index("--") + 2]

scene = bpy.context.scene
scene.render.fps = 24
scene.frame_start, scene.frame_end = 1, 100
arm = bpy.data.armatures.new("Rig")
rig = bpy.data.objects.new("Rig", arm)
scene.collection.objects.link(rig)
bpy.context.view_layer.objects.active = rig
bpy.ops.object.mode_set(mode='EDIT')
for name, head, tail in (("head", (0, 0, 1.6), (0, 0, 1.9)), ("foot.L", (0.2, 0, 0.1), (0.2, -0.2, 0.0))):
    b = arm.edit_bones.new(name)
    b.head, b.tail = head, tail
bpy.ops.object.mode_set(mode='OBJECT')
proxy = bpy.data.objects.new("hand.R follower", None)
proxy["sound_scrub_bone_arm"] = "OtherRig"
proxy["sound_scrub_bone"] = "hand.R"
scene.collection.objects.link(proxy)
# A speaker of the user's own, which FoleyStudio must leave alone.
own = bpy.data.objects.new("My speaker", bpy.data.speakers.new("My speaker"))
scene.collection.objects.link(own)

ss.register()
ss.fs_connect(port)
deadline = time.monotonic() + 60
while time.monotonic() < deadline and ss._fs["connected"]:
    ss.fs_tick()
    # A command from the test: fix a group's empty to something by hand (a constraint, a nudge).
    hand = os.path.join(work, "hand")
    if os.path.exists(hand):
        with open(hand) as f:
            gname = f.read().strip()
        e = scene.objects[gname]
        e.location.x += 1.0
        c = e.constraints.new('COPY_ROTATION')
        c.target = rig
        os.remove(hand)
    goto = os.path.join(work, "goto")
    if os.path.exists(goto):
        with open(goto) as f:
            scene.frame_current = int(f.read())
        os.remove(goto)
    state = {
        "frame": scene.frame_current,
        "use_audio": scene.use_audio,
        "speakers": [
            {"name": o.name, "managed": ss.FS_ID in o.data.keys(), "parent": o.parent.name if o.parent else None,
             "parent_type": o.parent_type, "parent_bone": o.parent_bone,
             "start": ss.fs_sound_strip(o).frame_start if ss.fs_sound_strip(o) else None,
             "end": ss.fs_sound_strip(o).frame_end if ss.fs_sound_strip(o) else None,
             "sound": os.path.basename(o.data.sound.filepath) if o.data.sound else "",
             "volume": o.data.volume, "muted": o.data.muted}
            for o in scene.objects if o.type == 'SPEAKER'],
        "empties": [
            {"name": o.name, "group": o.get(ss.FR_GROUP), "parent": o.parent.name if o.parent else None,
             "parent_type": o.parent_type, "parent_bone": o.parent_bone, "constraints": len(o.constraints),
             "location": [round(v, 4) for v in o.location]}
            for o in scene.objects if o.type == 'EMPTY' and ss.FR_GROUP in o.keys()],
    }
    tmp = os.path.join(work, "state.tmp")
    with open(tmp, "w") as f:
        json.dump(state, f)
    try:
        os.replace(tmp, os.path.join(work, "state.json"))
    except PermissionError:
        pass   # the test is reading it just now (Windows): written again next round
    if os.path.exists(os.path.join(work, "stop")):
        break
    time.sleep(0.01)
print("LINK ENDED:", ss._fs["status"], "connected" if ss._fs["connected"] else "disconnected", flush=True)
ss.fs_disconnect()
