bl_info = {
    "name": "Sound Scrub Copy",
    "author": "Claude",
    "version": (1, 4, 0),
    "blender": (5, 0, 0),
    "location": "View3D > Sidebar > FoleyRec > Sound Scrub",
    "description": "Bake the scene into a light copy for fast scrubbing while placing sounds, "
                   "then bring speakers and sound strips back into the original file. Links live with "
                   "FoleyStudio (frames, speakers on bones, sound here in 3D or there)",
    "category": "Sequencer",
}

"""
Part of the FoleyRec add-on (blender_addon/foleyrec_import), which registers it. Kept as one
self-contained module, with no imports from the package: background bakes run this file as a
script (`--python sound_scrub.py -- --sound-scrub-build ...`), and RemoteRender ships it on its
own and runs `import sound_scrub as m; m.cli()`. `bl_info` stays for that standalone use.

Workflow
--------
Original file  ->  "Create Scrub Copy"
    Saves <name>_scrub.blend next to the file and bakes it in a background Blender
    (your session stays usable). In the copy every mesh is a plain mesh: deformation
    plays from a .pc2 point cache (Mesh Cache modifier), movement is baked to keys,
    rigs / drivers / constraints / modifiers / sims / lights are gone, Simplify is on,
    viewports are Solid and playback is "Sync to Audio" with audio scrubbing on.
    Bones whose names match "Bone Empties" get an empty that follows the bone, so a
    speaker can be parented to it (and is re-parented to the real bone on import).
    "What to Bake" limits the bake to picked objects (a picked rig brings its meshes
    and everything parented under it): the rest of the scene is hidden while baking,
    so Blender does not evaluate it, and is kept as a still or left out. Whatever the
    picked objects depend on is still evaluated, so they keep interacting.

Scrub copy  ->  add / move / key speakers, add sound strips in the Sequencer
            ->  "Export Sounds & Return" (or just "Export Sounds")
    Writes <original>_sounds.blend + .json next to the original, opens the original
    and imports them. Nothing is saved in the original until you save it.

Original file  ->  "Import Sounds" re-imports the last export at any time.
    It also takes any other .blend (e.g. a scrub copy of an earlier version): a background
    Blender exports that file's sounds to a temp folder, then they are imported here.

FoleyStudio (the FoleyRec editor) can be linked live: see "FOLEYSTUDIO LINK" at the end.
"""

import bpy
import json
import math
import os
import queue
import socket
import struct
import subprocess
import sys
import threading
import time

from bpy.app.handlers import persistent
from bpy.props import BoolProperty, EnumProperty, FloatProperty, IntProperty, StringProperty

SRC_KEY = "sound_scrub_source"        # scene prop in a scrub copy: path of the original
BAKE_SET_KEY = "sound_scrub_bake_set"  # scene prop (JSON): what to bake, see bake_set()
SIM_OFF = {'CLOTH', 'SOFT_BODY', 'PARTICLE_SYSTEM', 'PARTICLE_INSTANCE', 'FLUID',
           'DYNAMIC_PAINT', 'EXPLODE', 'OCEAN'}
RIG_MODS = {'ARMATURE', 'HOOK', 'MESH_DEFORM', 'SURFACE_DEFORM', 'LATTICE'}   # follow a rig
# "Armature Only": refinements turned off on rigged meshes. Modifiers that build the
# mesh (mirror, mask, solidify, array ...) stay, or parts of the character would vanish.
REFINE_OFF = SIM_OFF | {'CORRECTIVE_SMOOTH', 'SMOOTH', 'LAPLACIANSMOOTH', 'SHRINKWRAP', 'DISPLACE',
                        'SUBSURF', 'MULTIRES', 'NODES', 'VERTEX_WEIGHT_PROXIMITY',
                        'VERTEX_WEIGHT_EDIT', 'VERTEX_WEIGHT_MIX', 'DATA_TRANSFER', 'NORMAL_EDIT',
                        'WEIGHTED_NORMAL', 'CAST', 'WAVE', 'SIMPLE_DEFORM', 'WARP', 'BEVEL',
                        'UV_PROJECT', 'UV_WARP'}
PROXY_ARM = "sound_scrub_bone_arm"    # object props on bone-follow empties
PROXY_BONE = "sound_scrub_bone"
# The FoleyRec add-on's marks (see __init__.py): a group's empty, and the speakers of a project.
FR_PROJECT = "foleyrec_project"
FR_GROUP = "foleyrec_group"
FR_TAKE = "foleyrec_take"
BAKED_COLL = "SoundScrub_Baked"
FORMAT_VERSION = 1

MESHLIKE = {'MESH', 'CURVE', 'SURFACE', 'META', 'FONT'}
SIM_MODS = {'ARMATURE','CLOTH', 'SOFT_BODY', 'FLUID', 'DYNAMIC_PAINT', 'NODES', 'MESH_CACHE',
            'MESH_SEQUENCE_CACHE', 'OCEAN', 'EXPLODE', 'PARTICLE_INSTANCE', 'WAVE'}


# --------------------------------------------------------------------------- paths

def scrub_path_for(blend_path):
    stem, _ = os.path.splitext(blend_path)
    return stem + "_scrub.blend"


def pointer_path_for(blend_path):
    """Written by RemoteRender beside the original: where a scrub copy baked on
    another machine was laid out on this computer."""
    stem, _ = os.path.splitext(blend_path)
    return stem + "_scrub_location.txt"


def find_scrub(blend_path):
    """The newest scrub copy of this file: beside it, or where RemoteRender put one."""
    found = []
    local = scrub_path_for(blend_path)
    if os.path.isfile(local):
        found.append(local)
    try:
        with open(pointer_path_for(blend_path), encoding="utf-8") as f:
            remote = f.read().strip()
        if remote and os.path.isfile(remote):
            found.append(remote)
    except OSError:
        pass
    return max(found, key=os.path.getmtime) if found else None


def package_paths_for(original_path):
    stem, _ = os.path.splitext(original_path)
    return stem + "_sounds.blend", stem + "_sounds.json"


def is_scrub_copy(scene):
    return SRC_KEY in scene


# =========================================================================== BUILD
# Runs inside the background Blender on the saved copy.

def _status(path, **kw):
    kw["time"] = time.time()
    tmp = path + ".tmp"
    with open(tmp, "w") as f:
        json.dump(kw, f)
    os.replace(tmp, path)


def _fix_tweak_mode():
    # Rigs saved in NLA tweak mode load frozen in a background session until toggled.
    for ob in bpy.data.objects:
        ad = ob.animation_data
        if ob.library is None and ad and ad.use_tweak_mode:
            ad.use_tweak_mode = False
            ad.use_tweak_mode = True


def _eval_coords(ob_eval, np):
    if ob_eval.type == 'MESH':
        me = ob_eval.data
        n = len(me.vertices)
        co = np.empty(n * 3, dtype=np.float32)
        me.vertices.foreach_get("co", co)
        return co
    me = ob_eval.to_mesh()
    try:
        if me is None:
            return np.empty(0, dtype=np.float32)
        co = np.empty(len(me.vertices) * 3, dtype=np.float32)
        me.vertices.foreach_get("co", co)
        return co
    finally:
        ob_eval.to_mesh_clear()


def _fingerprint(co, np):
    n = co.size // 3
    if n == 0:
        return co
    idx = np.linspace(0, n - 1, min(n, 4096)).astype(np.int64)
    return co.reshape(-1, 3)[idx].copy()


def _mat_flat(m):
    return [m[r][c] for r in range(4) for c in range(4)]


def _bone_parent_matrix(arm_eval, bone_name):
    """World matrix a child parented to this bone is relative to (bone at its tail)."""
    pb = arm_eval.pose.bones.get(bone_name)
    if pb is None:
        return arm_eval.matrix_world.copy()
    m = pb.matrix.copy()
    m.translation = pb.tail
    return arm_eval.matrix_world @ m


def _key_transforms(ob, frames, mats, np, action_name):
    """mats: (F, 4, 4) world matrices. Keys loc / quaternion / scale, linear."""
    from mathutils import Matrix
    n = len(frames)
    loc = np.empty((n, 3)); rot = np.empty((n, 4)); scl = np.empty((n, 3))
    prev = None
    for i in range(n):
        l, q, s = Matrix(mats[i].tolist()).decompose()
        if prev is not None and prev.dot(q) < 0.0:
            q.negate()
        prev = q
        loc[i] = l; rot[i] = q; scl[i] = s
    ob.rotation_mode = 'QUATERNION'
    act = bpy.data.actions.new(action_name)
    ad = ob.animation_data_create()
    ad.action = act
    fr = np.asarray(frames, dtype=np.float64)
    for path, arr in (("location", loc), ("rotation_quaternion", rot), ("scale", scl)):
        for i in range(arr.shape[1]):
            col = arr[:, i]
            fc = act.fcurve_ensure_for_datablock(ob, path, index=i)
            if np.ptp(col) < 1e-6:
                fc.keyframe_points.add(1)
                fc.keyframe_points[0].co = (fr[0], col[0])
                fc.keyframe_points[0].interpolation = 'LINEAR'
            else:
                fc.keyframe_points.add(n)
                co = np.empty(n * 2); co[0::2] = fr; co[1::2] = col
                fc.keyframe_points.foreach_set("co", co)
                fc.keyframe_points.foreach_set("interpolation", [1] * n)
            fc.update()


def _key_value(idblock, path, frames, values, np):
    ad = idblock.animation_data_create()
    act = ad.action or bpy.data.actions.new(idblock.name + "_baked")
    ad.action = act
    fc = act.fcurve_ensure_for_datablock(idblock, path, index=0)
    n = len(frames)
    co = np.empty(n * 2); co[0::2] = frames; co[1::2] = values
    fc.keyframe_points.add(n)
    fc.keyframe_points.foreach_set("co", co)
    fc.keyframe_points.foreach_set("interpolation", [1] * n)
    fc.update()


def _obj_key(o):
    return [o.name, o.library.filepath if o.library else None]


def _obj_from_key(k):
    return bpy.data.objects.get((k[0], k[1]))


def _mem_rss():
    """This process's resident memory in bytes (0 if unknown)."""
    try:
        if sys.platform == "win32":
            import ctypes
            from ctypes import wintypes

            class PMC(ctypes.Structure):
                _fields_ = [("cb", wintypes.DWORD), ("PageFaultCount", wintypes.DWORD),
                            ("PeakWorkingSetSize", ctypes.c_size_t), ("WorkingSetSize", ctypes.c_size_t),
                            ("QuotaPeakPagedPoolUsage", ctypes.c_size_t),
                            ("QuotaPagedPoolUsage", ctypes.c_size_t),
                            ("QuotaPeakNonPagedPoolUsage", ctypes.c_size_t),
                            ("QuotaNonPagedPoolUsage", ctypes.c_size_t),
                            ("PagefileUsage", ctypes.c_size_t), ("PeakPagefileUsage", ctypes.c_size_t)]
            pmc = PMC()
            pmc.cb = ctypes.sizeof(PMC)
            k32 = ctypes.WinDLL("kernel32")
            psapi = ctypes.WinDLL("psapi")
            k32.GetCurrentProcess.restype = wintypes.HANDLE
            psapi.GetProcessMemoryInfo(k32.GetCurrentProcess(), ctypes.byref(pmc), pmc.cb)
            return int(pmc.WorkingSetSize)
        with open("/proc/self/status") as f:
            for line in f:
                if line.startswith("VmRSS:"):
                    return int(line.split()[1]) * 1024
    except Exception:
        pass
    return 0


def _mem_free():
    """Memory the system can still hand out, in bytes (0 if unknown)."""
    try:
        if sys.platform == "win32":
            import ctypes

            class MS(ctypes.Structure):
                _fields_ = [("dwLength", ctypes.c_ulong), ("dwMemoryLoad", ctypes.c_ulong),
                            ("ullTotalPhys", ctypes.c_ulonglong), ("ullAvailPhys", ctypes.c_ulonglong),
                            ("ullTotalPageFile", ctypes.c_ulonglong), ("ullAvailPageFile", ctypes.c_ulonglong),
                            ("ullTotalVirtual", ctypes.c_ulonglong), ("ullAvailVirtual", ctypes.c_ulonglong),
                            ("ullAvailExtendedVirtual", ctypes.c_ulonglong)]
            ms = MS()
            ms.dwLength = ctypes.sizeof(MS)
            ctypes.windll.kernel32.GlobalMemoryStatusEx(ctypes.byref(ms))
            return int(ms.ullAvailPhys)
        with open("/proc/meminfo") as f:
            for line in f:
                if line.startswith("MemAvailable:"):
                    return int(line.split()[1]) * 1024
    except Exception:
        pass
    return 0


def auto_processes(n_frames, wanted=0):
    """Blenders to bake with: `wanted`, or as many as cores (4 threads each) and free
    memory (each holds the whole scene) allow, at most 16, at least 20 frames each."""
    if wanted and wanted > 0:
        return max(1, min(int(wanted), max(1, n_frames // 2)))
    cpus = os.cpu_count() or 4
    rss, free = _mem_rss(), _mem_free()
    by_mem = 1 + int(free * 0.8 // rss) if rss > 0 and free > 0 else 2
    return max(1, min(cpus // 4, by_mem, 16, max(1, n_frames // 20)))


def bake_set(scene, args=None):
    """What to bake. Kept as JSON in a plain scene property so a background Blender
    (and a RemoteRender machine, which gets the saved file) reads it without the
    add-on being enabled. Keys given in args win.
    only: names to bake (empty: everything), skip: names to leave out,
    rest: 'FREEZE' / 'DROP' for what is not picked, skip_sims / mods_off: modifiers
    turned off on the baked objects."""
    d = {"only": [], "skip": [], "rest": "FREEZE", "skip_sims": False, "mods_off": "",
         "armature_only": False}   # armature_only: rigged meshes keep only what follows the rig
    try:
        d.update(json.loads(scene.get(BAKE_SET_KEY) or "{}"))
    except (ValueError, TypeError):
        pass
    for k in list(d):
        if args and args.get(k) is not None:
            d[k] = args[k]
    return d


def _family(names, objects):
    """The named objects, everything parented under them, and what a named rig
    deforms (with its children)."""
    names = set(names)
    picked = {o for o in objects if o.name in names}
    if not picked:
        return picked

    def under(o):
        p = o.parent
        while p is not None:
            if p in picked:
                return True
            p = p.parent
        return False
    picked |= {o for o in objects if under(o)}
    arms = {o for o in picked if o.type == 'ARMATURE'}
    if arms:
        picked |= {o for o in objects
                   if any(getattr(m, "object", None) in arms for m in o.modifiers)}   # armature, hook, ...
        picked |= {o for o in objects if under(o)}
    return picked


def _mods_to_skip(objects, bs):
    pats = [s.strip().lower() for s in (bs.get("mods_off") or "").split(",") if s.strip()]
    out = []
    for o in objects:
        rigged = bs.get("armature_only") and any(m.type in RIG_MODS for m in o.modifiers)
        for m in o.modifiers:
            if not m.show_viewport:
                continue
            if (bs.get("skip_sims") and m.type in SIM_OFF) or \
                    (rigged and m.type in REFINE_OFF) or \
                    any(p in m.name.lower() or p == m.type.lower() for p in pats):
                out.append([_obj_key(o), m.name])
    return out


def _apply_limits(hide, mods):
    """Hide objects so the depsgraph stops evaluating them (unless something visible
    needs them) and turn modifiers off. Every Blender of a bake does the same."""
    # Measured: hide_set (the eye) does not stop evaluation, "disable in viewports"
    # and excluding the collection do. Linked objects cannot be disabled, so whole
    # collections of hidden objects are excluded as well.
    vl = bpy.context.view_layer
    hidden = set()
    for k in hide:
        o = _obj_from_key(k)
        if o is None:
            continue
        hidden.add(o)
        try:
            o.hide_viewport = True
        except Exception:
            pass

    def walk(lc):
        objs = lc.collection.all_objects
        if len(objs) and all(o in hidden for o in objs):
            lc.exclude = True
            return
        for ch in lc.children:
            walk(ch)
    if hidden:
        for ch in vl.layer_collection.children:
            walk(ch)
    for k, name in mods:
        o = _obj_from_key(k)
        m = o.modifiers.get(name) if o else None
        if m is not None:
            try:
                m.show_viewport = False
            except Exception:
                pass


def _apply_settings(scene, args):
    r = scene.render
    r.use_simplify = True
    r.simplify_subdivision = args["max_subdiv"]
    r.simplify_child_particles = 0.0
    r.simplify_volumes = 0.0


def _frame_grid(scene, args):
    f0 = args.get("frame_start")
    f1 = args.get("frame_end")
    f0 = scene.frame_start if f0 in (None, "") else int(f0)
    f1 = scene.frame_end if f1 in (None, "") else int(f1)
    step = max(1, int(args.get("frame_step") or 1))
    frames = list(range(f0, f1 + 1, step))
    if frames[-1] != f1:
        frames.append(frames[-1] + step)   # stay on the fixed-rate grid the cache needs
    return f0, f1, step, frames


def run_build(args):
    import numpy as np

    status = args["status_path"]
    try:
        _status(status, state="running", msg="Preparing")
        _build(args, np)
    except Exception as e:
        import traceback
        traceback.print_exc()
        _status(status, state="error", msg="%s: %s" % (type(e).__name__, e))
        sys.stdout.flush()
        os._exit(1)
    sys.stdout.flush()
    os._exit(0)  # skip slow teardown of a huge file


def cli():
    """Entry point for other tools (RemoteRender):
    blender -b scene.blend --python-expr "import sound_scrub as m; m.cli()" -- args.json"""
    argv = sys.argv[sys.argv.index("--") + 1:] if "--" in sys.argv else []
    with open(argv[-1]) as f:
        args = json.load(f)
    if args.get("chunk"):
        run_chunk(args)
    elif args.get("export"):
        run_export(args)
    else:
        run_build(args)


def run_export(args):
    """Background Blender on any .blend (a scrub copy or not): export its speakers and strips
    to <args["out_stem"]>_sounds.* and write the outcome to args["result"]."""
    import traceback
    res = {"ok": False}
    try:
        scene = bpy.context.scene
        original = scene.get(SRC_KEY) or bpy.data.filepath
        path, n_s, n_t, warns = export_sounds(scene, original, args["out_stem"])
        res = {"ok": True, "json": path, "speakers": n_s, "strips": n_t, "warnings": warns}
    except Exception as e:
        traceback.print_exc()
        res = {"ok": False, "error": "%s: %s" % (type(e).__name__, e)}
    with open(args["result"], "w") as f:
        json.dump(res, f)
    sys.stdout.flush()
    os._exit(0)  # skip slow teardown of a huge file


# ---------------------------------------------------------------- one stretch of frames

class _Cancelled(Exception):
    pass


def _bake_chunk(plan, frames, out_dir, np, on_progress, lead_in=0, cancel_path=None,
                heartbeat_path=None):
    """Evaluate `frames` and write what the plan asks for into out_dir:
    d<i>.bin raw float32 coords per deforming object, mats.npy, bones.npy, lens.npy,
    meta.json (vertex-count changes, which objects moved inside the stretch)."""
    scene = bpy.context.scene
    deform = [(_obj_from_key(k), n) for k, n in plan["deform"]]
    track = [_obj_from_key(k) for k in plan["track"]]
    bones = [(_obj_from_key(k), b) for k, b in plan["bones"]]
    lens_objs = [_obj_from_key(k) for k in plan["lens"]]
    os.makedirs(out_dir, exist_ok=True)
    files = [open(os.path.join(out_dir, "d%d.bin" % i), "wb") for i in range(len(deform))]
    n = len(frames)
    mats = np.zeros((n, len(track), 4, 4))
    bmats = np.zeros((n, len(bones), 4, 4))
    lens = np.zeros((n, len(lens_objs)))
    first = [None] * len(deform)
    fps0 = {}
    changed, varying = set(), set()
    start = frames[0]
    for f in range(max(plan["f0"], start - lead_in), start):   # history for anything that needs it
        scene.frame_set(f)
    last_beat = 0.0
    try:
        for i, fr in enumerate(frames):
            scene.frame_set(fr)
            dg = bpy.context.evaluated_depsgraph_get()
            for j, o in enumerate(track):
                mats[i, j] = np.array(o.evaluated_get(dg).matrix_world)
            for j, (arm, bn) in enumerate(bones):
                bmats[i, j] = np.array(_bone_parent_matrix(arm.evaluated_get(dg), bn))
            for j, o in enumerate(lens_objs):
                lens[i, j] = o.evaluated_get(dg).data.lens
            for j, (o, nv) in enumerate(deform):
                if j in varying:
                    continue
                co = _eval_coords(o.evaluated_get(dg), np)
                if co.size != nv * 3:
                    varying.add(j)
                    continue
                if first[j] is None:
                    first[j] = co.copy()
                    fps0[j] = _fingerprint(co, np)
                elif j not in changed and not np.allclose(co, first[j], atol=1e-6):
                    changed.add(j)
                files[j].write(co.astype("<f4", copy=False).tobytes())
            on_progress(i + 1, n)
            now = time.time()
            if now - last_beat > 3:
                last_beat = now
                if cancel_path and os.path.exists(cancel_path):
                    raise _Cancelled()
                if heartbeat_path and os.path.exists(heartbeat_path) and \
                        now - os.path.getmtime(heartbeat_path) > 180:
                    raise _Cancelled()   # the Blender that started this one is gone
    finally:
        for f in files:
            f.close()
    np.save(os.path.join(out_dir, "mats.npy"), mats)
    np.save(os.path.join(out_dir, "bones.npy"), bmats)
    np.save(os.path.join(out_dir, "lens.npy"), lens)
    np.savez(os.path.join(out_dir, "fp.npz"), **{"f%d" % j: v for j, v in fps0.items()})
    with open(os.path.join(out_dir, "meta.json"), "w") as f:
        json.dump({"changed": sorted(changed), "varying": sorted(varying), "frames": n}, f)


def run_chunk(args):
    """A helper Blender: one stretch of the animation (started by _build)."""
    import numpy as np
    st = args["status_path"]
    try:
        with open(args["plan_path"]) as f:
            plan = json.load(f)
        scene = bpy.context.scene
        _fix_tweak_mode()
        _apply_settings(scene, plan["args"])
        _apply_limits(plan.get("hide", []), plan.get("mods_off", []))
        t0 = time.time()

        def prog(done, total):
            if done % 3 == 0 or done == total:
                _status(st, state="running", done=done, total=total, started=t0)
        _status(st, state="running", done=0, total=len(args["frames"]), started=t0)
        _bake_chunk(plan, args["frames"], args["out_dir"], np, prog, plan.get("lead_in", 0),
                    plan.get("cancel_path"), plan["args"]["status_path"])
        _status(st, state="done", done=len(args["frames"]), total=len(args["frames"]), started=t0)
    except _Cancelled:
        _status(st, state="error", msg="cancelled")
        os._exit(1)
    except Exception as e:
        import traceback
        traceback.print_exc()
        _status(st, state="error", msg="%s: %s" % (type(e).__name__, e))
        sys.stdout.flush()
        os._exit(1)
    sys.stdout.flush()
    os._exit(0)


def _read_json(path):
    try:
        with open(path) as f:
            return json.load(f)
    except (OSError, ValueError):
        return None


def _tail(path, n=15):
    try:
        with open(path, "rb") as f:
            f.seek(0, os.SEEK_END)
            f.seek(max(0, f.tell() - 8000))
            return b"\n".join(f.read().splitlines()[-n:]).decode("utf-8", "replace")
    except OSError:
        return ""


def _clock(sec):
    sec = int(max(0, sec))
    return "%d:%02d:%02d" % (sec // 3600, sec % 3600 // 60, sec % 60) if sec >= 3600 \
        else "%d:%02d" % (sec // 60, sec % 60)


def _build(args, np):
    status = args["status_path"]
    scene = bpy.context.scene
    if scene.name != args.get("scene", scene.name):
        print("Sound Scrub: baking scene '%s' (file's active scene), asked for '%s'"
              % (scene.name, args["scene"]))
    vl = bpy.context.view_layer
    t0 = time.time()

    _fix_tweak_mode()
    _apply_settings(scene, args)
    f0, f1, step, frames = _frame_grid(scene, args)
    nF = len(frames)

    cache_dir_abs = bpy.path.abspath(args["cache_dir"])
    os.makedirs(cache_dir_abs, exist_ok=True)
    for fn in os.listdir(cache_dir_abs):
        if fn.endswith(".pc2"):
            try:
                os.remove(os.path.join(cache_dir_abs, fn))
            except OSError:
                pass
    work_dir = os.path.join(cache_dir_abs, "_parts")
    import shutil
    shutil.rmtree(work_dir, ignore_errors=True)
    os.makedirs(work_dir, exist_ok=True)
    cancel_path = os.path.join(cache_dir_abs, "cancel")
    if os.path.exists(cancel_path):
        os.remove(cancel_path)

    # ---------------------------------------------------------------- collect
    speakers = [o for o in scene.objects if o.type == 'SPEAKER']
    visible = {o for o in vl.objects if o.visible_get(view_layer=vl)}
    all_meshes = [o for o in vl.objects if o.type in MESHLIKE and o in visible]
    cams = {o for o in vl.objects if o.type == 'CAMERA' and o in visible}
    if scene.camera:
        cams.add(scene.camera)
    for mk in scene.timeline_markers:
        if mk.camera:
            cams.add(mk.camera)
    cams = list(cams)
    all_empties = [o for o in vl.objects if o.type == 'EMPTY' and o in visible]

    # what to bake: everything, or the picked objects and their families
    bs = bake_set(scene, args)
    pool = list(vl.objects)
    only = _family(bs["only"], pool)
    skipped = _family(bs["skip"], pool)
    selective = bool(only)
    if bs["only"] and not only:
        raise RuntimeError("None of the objects picked under What to Bake are in this scene")

    def baked(o):
        return o not in skipped and (not selective or o in only)
    meshes = [o for o in all_meshes if baked(o)]
    empties = [o for o in all_empties if baked(o)]
    for sp in speakers:   # what a speaker is parented to is always baked
        p = sp.parent
        if p in all_meshes and p not in meshes:
            meshes.append(p)
        elif p in all_empties and p not in empties:
            empties.append(p)
    if not meshes:
        raise RuntimeError("Nothing to bake: the picked objects have no visible meshes")
    rel_arms = {o for o in only if o.type == 'ARMATURE'} | {
        m.object for o in meshes for m in o.modifiers if m.type == 'ARMATURE' and m.object}

    handled = set(meshes) | set(cams) | set(empties) | set(speakers)
    xform_only = []   # parents of speakers that would otherwise be deleted
    bone_targets = set()
    for sp in speakers:
        p = sp.parent
        if p is None:
            continue
        if sp.parent_type == 'BONE' and p.type == 'ARMATURE' and sp.parent_bone:
            bone_targets.add((p, sp.parent_bone))
        elif p not in handled and p not in xform_only:
            xform_only.append(p)

    pats = [s.strip().lower() for s in args["bone_patterns"].split(",") if s.strip()]
    if pats:
        for arm in vl.objects:
            if arm.type != 'ARMATURE' or arm not in visible or arm in skipped:
                continue
            if selective and arm not in rel_arms:
                continue
            for b in arm.data.bones:
                if b.use_deform and any(pt in b.name.lower() for pt in pats):
                    bone_targets.add((arm, b.name))
    bone_targets = sorted(bone_targets, key=lambda t: (t[0].name, t[1]))

    # ---------------------------------------------------------------- limit the scene
    fp_first = {}
    base_mesh = {}
    mods_off = _mods_to_skip(meshes, bs)
    _apply_limits([], mods_off)
    rest, hide = [], []
    if selective or skipped:
        needed = set(meshes) | set(empties) | set(cams) | set(speakers) | set(xform_only) \
            | {a for a, _ in bone_targets}
        for sp in speakers:
            p = sp.parent
            while p is not None:
                needed.add(p)
                p = p.parent
        if selective and bs["rest"] != 'DROP':
            rest = [o for o in all_meshes + all_empties if o not in needed and o not in skipped]
        if rest:   # a still of everything that is not baked, taken before it is hidden
            _status(status, state="running", msg="Freezing the rest of the scene (%d objects)" % len(rest))
            scene.frame_set(f0)
            dg = bpy.context.evaluated_depsgraph_get()
            for o in rest:
                oe = o.evaluated_get(dg)
                fp_first[o] = (np.array(oe.matrix_world, dtype=np.float64), None)
                if o.type not in MESHLIKE:
                    continue
                if o.type == 'MESH' and not o.modifiers and o.data.shape_keys is None:
                    base_mesh[o] = o.data
                else:
                    try:
                        base_mesh[o] = bpy.data.meshes.new_from_object(
                            oe, preserve_all_data_layers=False, depsgraph=dg)
                    except RuntimeError:
                        base_mesh[o] = None
        hide = [_obj_key(o) for o in vl.objects if o in visible and o not in needed]
        _apply_limits(hide, [])
        print("Sound Scrub: baking %d meshes, %d objects hidden, %d kept as a still, %d modifiers off"
              % (len(meshes), len(hide), len(rest), len(mods_off)))
    rest_meshes = [o for o in rest if o.type in MESHLIKE]
    rest_empties = [o for o in rest if o.type == 'EMPTY']

    # ---------------------------------------------------------------- sample for motion
    n_samples = 10
    sample_frames = sorted({int(round(f0 + (f1 - f0) * i / (n_samples - 1))) for i in range(n_samples)}
                           | {min(f1, f0 + 1)})
    moving, deforming = set(), set()
    candidates = set()
    for o in meshes:
        if any(m.type in SIM_MODS for m in o.modifiers) or getattr(o, "particle_systems", None) and len(o.particle_systems):
            candidates.add(o)

    for si, fr in enumerate(sample_frames):
        _status(status, state="running", msg="Scanning for motion %d/%d" % (si + 1, len(sample_frames)))
        scene.frame_set(fr)
        dg = bpy.context.evaluated_depsgraph_get()
        for o in meshes + cams + empties + xform_only:
            oe = o.evaluated_get(dg)
            mw = np.array(oe.matrix_world, dtype=np.float64)
            fp = _fingerprint(_eval_coords(oe, np), np) if o.type in MESHLIKE else None
            if o not in fp_first:
                fp_first[o] = (mw, fp)
                continue
            mw0, fp0 = fp_first[o]
            if not np.allclose(mw, mw0, atol=1e-6):
                moving.add(o)
            if fp is not None and o not in deforming:
                if fp.shape != fp0.shape or not np.allclose(fp, fp0, atol=1e-6):
                    deforming.add(o)

    deform_cands = [o for o in meshes if o in deforming or o in candidates]

    # true vertex counts at first frame and cache budget
    scene.frame_set(f0)
    dg = bpy.context.evaluated_depsgraph_get()
    true_n = {o: _eval_coords(o.evaluated_get(dg), np).size // 3 for o in deform_cands}
    budget = args["cache_budget_gb"] * 1e9
    used = 0.0
    frozen_big = []
    keep_deform = []
    for o in sorted(deform_cands, key=lambda x: true_n[x]):
        size = true_n[o] * 12.0 * nF
        if true_n[o] == 0:
            continue
        if used + size > budget:
            frozen_big.append(o.name)
            continue
        used += size
        keep_deform.append(o)

    track = [o for o in meshes if o in moving or o in candidates or o in deforming] \
        + cams + empties + xform_only
    track = list(dict.fromkeys(track))
    lens_objs = [o for o in cams if o.data.animation_data]

    # ---------------------------------------------------------------- base meshes at f0
    _status(status, state="running", msg="Freezing base meshes")
    for o in meshes:
        oe = o.evaluated_get(dg)
        reuse = (o.type == 'MESH' and not o.modifiers and o.data.shape_keys is None
                 and o not in deforming and o not in candidates)
        if reuse:
            base_mesh[o] = o.data
        else:
            try:
                base_mesh[o] = bpy.data.meshes.new_from_object(oe, preserve_all_data_layers=False,
                                                              depsgraph=dg)
            except RuntimeError:
                base_mesh[o] = None

    # ---------------------------------------------------------------- the frame pass
    plan = {"f0": f0, "args": args, "lead_in": int(args.get("lead_in", 10)), "cancel_path": cancel_path,
            "deform": [[_obj_key(o), true_n[o]] for o in keep_deform],
            "track": [_obj_key(o) for o in track],
            "bones": [[_obj_key(a), b] for a, b in bone_targets],
            "lens": [_obj_key(o) for o in lens_objs],
            "hide": hide, "mods_off": mods_off}
    plan_path = os.path.join(work_dir, "plan.json")
    with open(plan_path, "w") as f:
        json.dump(plan, f)

    K = auto_processes(nF, int(args.get("processes") or 0))
    size = -(-nF // K)
    chunks = [frames[i:i + size] for i in range(0, nF, size)]
    K = len(chunks)
    procs = []
    exe = args.get("blender_bin") or bpy.app.binary_path
    me_file = os.path.abspath(__file__)
    for k in range(1, K):
        cdir = os.path.join(work_dir, "c%d" % k)
        os.makedirs(cdir, exist_ok=True)
        cargs = {"chunk": True, "plan_path": plan_path, "frames": chunks[k], "out_dir": cdir,
                 "status_path": os.path.join(cdir, "status.json")}
        apath = os.path.join(cdir, "args.json")
        with open(apath, "w") as f:
            json.dump(cargs, f)
        cmd = [exe, "-b", "-y"] + list(args.get("blender_prefix") or []) + [
            bpy.data.filepath, "--python", me_file, "--", "--sound-scrub-chunk", apath]
        log = open(os.path.join(cdir, "log.txt"), "wb")
        flags = 0
        if sys.platform == "win32":   # same priority as this Blender (a lower one starves them)
            flags = subprocess.CREATE_NO_WINDOW
        procs.append((k, subprocess.Popen(cmd, stdout=log, stderr=subprocess.STDOUT,
                                          stdin=subprocess.DEVNULL, creationflags=flags), cdir))
        log.close()

    t_pass = time.time()
    mine = {"done": 0}
    last = {"t": 0.0}

    def report(force=False):
        now = time.time()
        if not force and now - last["t"] < 2.0:
            return
        last["t"] = now
        # Speed counts frames being baked, not the minute a helper spends loading the
        # scene: each Blender's own frames over its own baking time, added up.
        done = mine["done"]
        fps, left, loading = 0.0, 0.0, 0
        own = len(chunks[0])

        def add(d, total, since):
            nonlocal fps, left
            if d >= total:
                return
            if d > 0 and now > since:
                rate = d / (now - since)
                fps += rate
                left = max(left, (total - d) / rate)
        add(mine["done"], own, t_pass)
        for k, p, cdir in procs:
            s = _read_json(os.path.join(cdir, "status.json")) or {}
            d = int(s.get("done") or 0)
            done += d
            if p.poll() is not None and p.returncode != 0:
                raise RuntimeError("helper Blender %d stopped: %s\n%s" % (
                    k, s.get("msg") or "exit code %s" % p.returncode, _tail(os.path.join(cdir, "log.txt"))))
            if not s.get("started"):
                loading += 1
                left = max(left, 60.0)
            else:
                add(d, len(chunks[k]), float(s["started"]))
        el = now - t_pass
        if fps <= 0 and el > 0:
            fps = done / el
        _status(status, state="running", done=done, total=nF, fps=round(fps, 2), processes=K,
                eta=round(left), elapsed=round(el),
                loading=loading,
                msg="Baking %d/%d frames, %.1f fps%s, %s left" % (
                    done, nF, fps, ", %d Blenders" % K + (" (%d still loading)" % loading if loading else "")
                    if K > 1 else "", _clock(left)))

    def prog(done, total):
        mine["done"] = done
        report()

    try:
        _bake_chunk(plan, chunks[0], os.path.join(work_dir, "c0"), np, prog, 0, cancel_path)
        while any(p.poll() is None for _, p, _ in procs):
            report()
            if os.path.exists(cancel_path):
                raise _Cancelled()
            time.sleep(1.0)
        report(force=True)
    except BaseException:
        with open(cancel_path, "w") as f:
            f.write("stop")
        for _, p, _ in procs:
            try:
                p.kill()
            except OSError:
                pass
        raise
    pass_seconds = time.time() - t_pass
    pass_fps = nF / pass_seconds if pass_seconds > 0 else 0.0

    # ---------------------------------------------------------------- join the stretches
    _status(status, state="running", msg="Joining %d stretches (%.1f fps)" % (K, pass_fps),
            fps=round(pass_fps, 2), done=nF, total=nF, processes=K)
    cdirs = [os.path.join(work_dir, "c%d" % k) for k in range(K)]
    metas = [_read_json(os.path.join(c, "meta.json")) for c in cdirs]
    if any(m is None for m in metas):
        raise RuntimeError("a stretch of frames is missing its results")
    fpz = [np.load(os.path.join(c, "fp.npz")) for c in cdirs]
    mats_all = np.concatenate([np.load(os.path.join(c, "mats.npy")) for c in cdirs])
    bones_all = np.concatenate([np.load(os.path.join(c, "bones.npy")) for c in cdirs])
    lens_all = np.concatenate([np.load(os.path.join(c, "lens.npy")) for c in cdirs])
    pc2_path = {}
    varying = []
    for j, o in enumerate(keep_deform):
        if any(j in m["varying"] for m in metas):
            varying.append(o.name)
            continue
        moved = any(j in m["changed"] for m in metas)
        if not moved:
            prints = [z["f%d" % j] for z in fpz if ("f%d" % j) in z.files]
            moved = any(not np.allclose(p, prints[0], atol=1e-6) for p in prints[1:])
        if not moved:
            continue
        path = os.path.join(cache_dir_abs, bpy.path.clean_name(o.name) + ".pc2")
        with open(path, "wb") as out:
            out.write(struct.pack("<12siiffi", b"POINTCACHE2\0", 1, true_n[o], float(f0), float(step), nF))
            for c in cdirs:
                with open(os.path.join(c, "d%d.bin" % j), "rb") as src:
                    shutil.copyfileobj(src, out, 1 << 22)
        pc2_path[o] = path
    for z in fpz:
        z.close()
    shutil.rmtree(work_dir, ignore_errors=True)
    mats = {o: mats_all[:, j] for j, o in enumerate(track)}
    bone_mats = {(a.name, b): bones_all[:, j] for j, (a, b) in enumerate(bone_targets)}
    cam_lens = {o: lens_all[:, j] for j, o in enumerate(lens_objs)}
    bone_targets = [(a.name, b) for a, b in bone_targets]

    # ---------------------------------------------------------------- rebuild scene
    _status(status, state="running", msg="Building light scene")
    root = bpy.data.collections.new(BAKED_COLL)
    scene.collection.children.link(root)
    sub_colls = {}

    def coll_for(o):
        key = o.users_collection[0].name if o.users_collection else "Misc"
        c = sub_colls.get(key)
        if c is None:
            c = bpy.data.collections.new(key + " (baked)")
            root.children.link(c)
            sub_colls[key] = c
        return c

    def place(new, o):
        if o in track:
            arr = mats[o]
            if np.ptp(arr, axis=0).max() > 1e-6:
                _key_transforms(new, frames, arr, np, o.name + "_scrub")
                return
            m = arr[0]
        else:
            m = fp_first[o][0] if o in fp_first else np.array(o.matrix_world)
        from mathutils import Matrix
        new.matrix_world = Matrix(m.tolist())

    replaced = []  # (old, new, final_name)
    rel_cache = args["cache_dir"].rstrip("/\\")
    for o in meshes + rest_meshes:
        me = base_mesh.get(o)
        if me is None:
            continue
        new = bpy.data.objects.new(o.name + "__ss", me)
        coll_for(o).objects.link(new)
        place(new, o)
        new.display_type = o.display_type if o.display_type in {'SOLID', 'WIRE', 'BOUNDS'} else 'SOLID'
        new.color = o.color
        if o in pc2_path:
            md = new.modifiers.new("ScrubCache", 'MESH_CACHE')
            md.cache_format = 'PC2'
            md.filepath = rel_cache + "/" + os.path.basename(pc2_path[o])
            md.time_mode = 'FRAME'
            md.play_mode = 'SCENE'
            md.frame_start = float(f0)
            md.frame_scale = 1.0 / step
            md.interpolation = 'LINEAR'
        replaced.append((o, new, o.name))

    for o in cams:
        cd = o.data.copy()
        cd.animation_data_clear()
        new = bpy.data.objects.new(o.name + "__ss", cd)
        coll_for(o).objects.link(new)
        place(new, o)
        if o in cam_lens and np.ptp(cam_lens[o]) > 1e-6:
            _key_value(cd, "lens", frames, cam_lens[o], np)
        else:
            cd.lens = float(cam_lens[o][0]) if o in cam_lens else o.data.lens
        replaced.append((o, new, o.name))

    for o in empties + rest_empties + xform_only:
        new = bpy.data.objects.new(o.name + "__ss", None)
        if o.type == 'EMPTY':
            new.empty_display_type = o.empty_display_type
            new.empty_display_size = o.empty_display_size
            if o.instance_type == 'COLLECTION' and o.instance_collection:
                new.instance_type = 'COLLECTION'
                new.instance_collection = o.instance_collection
        else:
            new.empty_display_type = 'PLAIN_AXES'
            new.empty_display_size = 0.2
        coll_for(o).objects.link(new)
        place(new, o)
        replaced.append((o, new, o.name))

    bone_coll = None
    bone_proxy = {}
    for (an, bn) in bone_targets:
        if bone_coll is None:
            bone_coll = bpy.data.collections.new("Bone Empties")
            root.children.link(bone_coll)
        e = bpy.data.objects.new("BONE %s : %s" % (an, bn), None)
        e.empty_display_type = 'SPHERE'
        e.empty_display_size = 0.05
        e.show_in_front = True
        e[PROXY_ARM] = an
        e[PROXY_BONE] = bn
        bone_coll.objects.link(e)
        arr = bone_mats[(an, bn)]
        if np.ptp(arr, axis=0).max() > 1e-6:
            _key_transforms(e, frames, arr, np, e.name + "_scrub")
        else:
            from mathutils import Matrix
            e.matrix_world = Matrix(arr[0].tolist())
        bone_proxy[(an, bn)] = e

    # bone-parented speakers -> bone empty (same parent-inverse stays valid)
    for sp in speakers:
        if sp.parent and sp.parent_type == 'BONE':
            e = bone_proxy.get((sp.parent.name, sp.parent_bone))
            if e is not None:
                pinv = sp.matrix_parent_inverse.copy()
                sp.parent = e
                sp.parent_type = 'OBJECT'
                sp.parent_bone = ""
                sp.matrix_parent_inverse = pinv

    # Point only what survives at the replacements (a blanket user_remap would try to
    # relink objects inside library-override collections, which Blender refuses).
    new_of = {old: new for old, new, _ in replaced}
    for sp in speakers:
        if sp.parent in new_of:
            pinv = sp.matrix_parent_inverse.copy()
            sp.parent = new_of[sp.parent]
            sp.matrix_parent_inverse = pinv
        for c in sp.constraints:
            if getattr(c, "target", None) in new_of:
                c.target = new_of[c.target]
    if scene.camera in new_of:
        scene.camera = new_of[scene.camera]
    for mk in scene.timeline_markers:
        if mk.camera in new_of:
            mk.camera = new_of[mk.camera]

    # ---------------------------------------------------------------- delete the rest
    keep = set(speakers) | {n for _, n, _ in replaced} | set(bone_proxy.values())
    # objects only used inside instanced collections stay (they are not in the scene)
    doomed = list({o for o in scene.objects if o not in keep} | {old for old, _, _ in replaced})
    for sp in speakers:   # speakers keep only constraints whose targets survive
        for c in list(sp.constraints):
            tgt = getattr(c, "target", None)
            if tgt is not None and tgt not in keep:
                sp.constraints.remove(c)
    bpy.data.batch_remove(doomed)
    for _, new, name in replaced:
        new.name = name
        if new.data is not None and new.type == 'MESH' and new.data.users == 1 \
                and new.data.library is None and new.data.override_library is None:
            new.data.name = name

    # other scenes, scene drivers, rigid body, unused collections
    for sc in list(bpy.data.scenes):
        if sc != scene:
            bpy.data.scenes.remove(sc)
    scene.background_set = None
    if scene.animation_data:
        for d in list(scene.animation_data.drivers):
            scene.animation_data.drivers.remove(d)

    keep_colls = set()

    def mark_up(c):
        keep_colls.add(c)
    for o in keep:
        for c in o.users_collection:
            mark_up(c)
        if o.instance_type == 'COLLECTION' and o.instance_collection:
            stack = [o.instance_collection]
            while stack:
                c = stack.pop()
                keep_colls.add(c)
                stack.extend(c.children)
    # keep ancestors
    changed_c = True
    while changed_c:
        changed_c = False
        for c in bpy.data.collections:
            if c in keep_colls:
                continue
            if any(ch in keep_colls for ch in c.children):
                keep_colls.add(c)
                changed_c = True
    for c in list(scene.collection.children):
        if c not in keep_colls:
            scene.collection.children.unlink(c)
    for c in list(bpy.data.collections):
        if c not in keep_colls and c.library is None:
            bpy.data.collections.remove(c)

    for _ in range(3):
        bpy.data.orphans_purge(do_local_ids=True, do_linked_ids=True, do_recursive=True)

    # ---------------------------------------------------------------- playback settings
    scene[SRC_KEY] = args["original"]
    scene["sound_scrub_info"] = json.dumps({
        "built": time.strftime("%Y-%m-%d %H:%M"), "frames": [f0, f1, step],
        "deforming": len(pc2_path), "bake_fps": round(pass_fps, 2), "processes": K, "frozen_over_budget": frozen_big,
        "frozen_topology_changes": varying,
        "bake_only": sorted(bs["only"]) if selective else [], "left_out": sorted(bs["skip"]),
        "rest": bs["rest"] if selective else "", "stills": len(rest), "modifiers_off": len(mods_off),
    })
    scene.sync_mode = 'AUDIO_SYNC'
    scene.use_audio_scrub = True
    for scr in bpy.data.screens:
        for area in scr.areas:
            for sp in area.spaces:
                if sp.type == 'VIEW_3D':
                    sp.shading.type = 'SOLID'
                    sp.shading.show_shadows = False
                    sp.shading.show_cavity = False
                    sp.shading.show_xray = False

    relink_sounds(args["original"])   # only does something where the original is
    _status(status, state="running", msg="Saving")
    bpy.ops.wm.save_mainfile(filepath=bpy.data.filepath, compress=False)
    _status(status, state="done",
            fps=round(pass_fps, 2), processes=K, done=nF, total=nF,
            msg="Done in %s at %.1f fps (%d Blender%s): %d deforming, %d moving, %d bone empties"
                % (_clock(time.time() - t0), pass_fps, K, "s" if K > 1 else "", len(pc2_path),
                   sum(1 for _, n, _ in replaced if n.animation_data), len(bone_proxy)),
            frozen_over_budget=frozen_big, frozen_topology_changes=varying)


# =========================================================================== EXPORT

def _kp_list(fc):
    out = []
    for k in fc.keyframe_points:
        out.append([k.co[0], k.co[1], k.interpolation, k.handle_left[0], k.handle_left[1],
                    k.handle_right[0], k.handle_right[1], k.handle_left_type,
                    k.handle_right_type, k.easing])
    return out


def _kp_apply(fc, kps):
    fc.keyframe_points.add(len(kps))
    for k, d in zip(fc.keyframe_points, kps):
        k.co = (d[0], d[1])
        k.interpolation = d[2]
        k.handle_left_type = d[7]
        k.handle_right_type = d[8]
        k.handle_left = (d[3], d[4])
        k.handle_right = (d[5], d[6])
        k.easing = d[9]
    fc.update()


def _scene_fcurves(scene):
    ad = scene.animation_data
    if not ad or not ad.action:
        return []
    act = ad.action
    try:
        from bpy_extras import anim_utils
        cb = anim_utils.action_get_channelbag_for_slot(act, ad.action_slot)
        return list(cb.fcurves) if cb else []
    except Exception:
        return list(getattr(act, "fcurves", []))


STRIP_PROPS = ("frame_offset_start", "frame_offset_end", "sound_offset", "volume", "pan",
               "mute", "lock", "show_waveform", "pitch_correction", "color_tag")


def _top_strips(scene):
    se = scene.sequence_editor
    if not se:
        return []
    return [s for s in se.strips if s.type == 'SOUND' and s.sound]


def _walk(top, depth):
    top_depth = top.rstrip("/\\").count(os.sep)
    for d, subs, files in os.walk(top):
        if d.count(os.sep) - top_depth >= depth:
            subs[:] = []
        subs[:] = [x for x in subs if not x.endswith(("_cache", "fluid_cache"))]
        yield d, subs, files


def _original_file(fp, original):
    """Where a sound of the original lives on this computer: its path read from the
    original's folder (paths are kept relative to it), else the same file name
    in that folder or the one above it (two levels down)."""
    if not fp:
        return ""
    base = os.path.dirname(original)
    rel = fp[2:] if fp.startswith("//") else None
    first = os.path.normpath(os.path.join(base, rel.replace("\\", os.sep).replace("/", os.sep))) if rel is not None \
        else os.path.normpath(fp)
    if os.path.isfile(first):
        return first
    name = os.path.basename(fp.replace("\\", "/"))
    for top in (base, os.path.dirname(base)):
        for d, subs, files in _walk(top, 2):
            if name in files:
                return os.path.join(d, name)
    return ""


def relink_sounds(original):
    """Point this file's sounds at the original's sound files: a scrub copy laid out
    somewhere else (RemoteRender) has paths relative to the original's folder, and
    packed copies of sounds the original reads from disk. Packed sounds whose file is
    found stop being packed, so the original never gets a packed copy of every sound.
    Returns how many were changed."""
    if not original or not os.path.isfile(original):
        return 0
    changed = 0
    for snd in bpy.data.sounds:
        if snd.library:
            continue
        if not snd.packed_file and os.path.isfile(bpy.path.abspath(snd.filepath)):
            continue
        local = _original_file(snd.filepath, original)
        if not local:
            continue
        if snd.packed_file:
            try:
                snd.unpack(method='REMOVE')
            except (RuntimeError, TypeError):
                continue
        snd.filepath = local
        try:
            snd.reload()
        except (RuntimeError, AttributeError):
            pass
        changed += 1
    return changed


@persistent
def _on_load(_dummy):
    scene = bpy.context.scene
    if scene is not None and is_scrub_copy(scene):
        n = relink_sounds(scene[SRC_KEY])
        if n:
            print("Sound Scrub: pointed %d sound(s) at the original's files" % n)


def _strip_spec(o):
    st = fs_sound_strip(o)
    if st is None:
        return None
    return {"name": st.name, "frame_start": st.frame_start, "frame_end": st.frame_end, "mute": st.mute}


CON_SKIP = {"rna_type", "name", "type", "target", "subtarget", "pole_target", "pole_subtarget", "targets",
            "is_valid", "active", "show_expanded", "error_location", "error_rotation", "is_override_data_editable"}


def _parent_spec(p, o):
    if p is None:
        return None
    if PROXY_ARM in p.keys():
        return {"name": p[PROXY_ARM], "type": "BONE", "bone": p[PROXY_BONE]}
    if o.parent_type == 'BONE':
        return {"name": p.name, "type": "BONE", "bone": o.parent_bone}
    return {"name": p.name, "type": "OBJECT", "bone": ""}


def _constraint_spec(c):
    """A constraint as data. A target that is one of a scrub copy's bone empties is written as its
    rig and bone, so in the original the constraint points at the real bone."""
    d = {"type": c.type, "name": c.name, "props": {}}
    for p in c.bl_rna.properties:
        if p.is_readonly or p.identifier in CON_SKIP or p.type not in {'BOOLEAN', 'INT', 'FLOAT', 'ENUM', 'STRING'}:
            continue
        v = getattr(c, p.identifier)
        if p.type == 'ENUM' and p.is_enum_flag:
            v = sorted(v)
        elif hasattr(v, "__len__") and not isinstance(v, str):
            v = [list(x) if hasattr(x, "__len__") else x for x in v]
        d["props"][p.identifier] = v
    for t, sub in (("target", "subtarget"), ("pole_target", "pole_subtarget")):
        tgt = getattr(c, t, None)
        if tgt is None:
            continue
        if PROXY_ARM in tgt.keys():
            d[t] = {"object": tgt[PROXY_ARM], "bone": tgt[PROXY_BONE]}
        else:
            d[t] = {"object": tgt.name, "bone": getattr(c, sub, "") or ""}
    return d


def _apply_constraint(scene, ob, d, warnings):
    c = ob.constraints.new(d["type"])
    c.name = d["name"]
    for t, sub in (("target", "subtarget"), ("pole_target", "pole_subtarget")):
        spec = d.get(t)
        if not spec:
            continue
        tgt = _scene_object(scene, spec["object"])
        if tgt is None or (spec["bone"] and tgt.type != 'ARMATURE'):
            # In a scrub copy, a bone is followed through its empty.
            proxy = next((o for o in scene.objects if o.get(PROXY_ARM) == spec["object"]
                          and o.get(PROXY_BONE) == spec["bone"]), None) if spec["bone"] else None
            if proxy is None and tgt is None:
                warnings.append("%s: constraint %s: %s not found" % (ob.name, c.name, spec["object"]))
                continue
            if proxy is not None:
                setattr(c, t, proxy)
                continue
        setattr(c, t, tgt)
        if spec["bone"] and tgt.type == 'ARMATURE':
            setattr(c, sub, spec["bone"])
    for k, v in d["props"].items():
        try:
            setattr(c, k, v)
        except (TypeError, AttributeError, ValueError):
            pass


def _empty_specs(scene, ids):
    """FoleyStudio's / FoleyRec's group empties: carried to the original with their parent,
    constraints and animation, so the speakers parented to them land on them there too."""
    out = []
    for o in scene.objects:
        if o.type != 'EMPTY' or FR_GROUP not in o.keys():
            continue
        ad = o.animation_data
        act = ad.action if ad else None
        if act:
            ids.add(act)
        out.append({
            "name": o.name, "parent": _parent_spec(o.parent, o),
            "matrix_parent_inverse": _mat_flat(o.matrix_parent_inverse), "matrix_world": _mat_flat(o.matrix_world),
            "location": list(o.location), "rotation_mode": o.rotation_mode,
            "rotation_euler": list(o.rotation_euler), "rotation_quaternion": list(o.rotation_quaternion),
            "rotation_axis_angle": list(o.rotation_axis_angle), "scale": list(o.scale),
            "hide_viewport": o.hide_viewport, "hide_render": o.hide_render, "hidden": o.hide_get(),
            "collections": [c.name for c in o.users_collection],
            "props": {k: o[k] for k in o.keys() if isinstance(o[k], (str, int, float))},
            "display": [o.empty_display_type, o.empty_display_size], "color": list(o.color),
            "constraints": [_constraint_spec(c) for c in o.constraints],
            "action": act.name if act else None,
            "slot": ad.action_slot.identifier if (act and ad.action_slot) else None,
        })
    return out


def _import_empties(scene, specs, loaded_act, fallback_coll, warnings):
    from mathutils import Matrix
    mat = lambda flat: Matrix([flat[i * 4:i * 4 + 4] for i in range(4)])
    for spec in specs:
        props = spec.get("props", {})
        e = next((o for o in scene.objects if o.type == 'EMPTY' and o.library is None
                  and o.get(FR_PROJECT) == props.get(FR_PROJECT) and o.get(FR_GROUP) == props.get(FR_GROUP)), None)
        if e is None:
            e = bpy.data.objects.new(spec["name"], None)
            colls = [c for c in (bpy.data.collections.get(n) for n in spec["collections"])
                     if c is not None and c.library is None and c.name != BAKED_COLL] or [fallback_coll()]
            for c in colls:
                c.objects.link(e)
        e.name = spec["name"]
        for k, v in props.items():
            e[k] = v
        e.empty_display_type, e.empty_display_size = spec["display"]
        e.color = spec["color"]
        par, parented = spec["parent"], False
        e.parent = None
        if par:
            p = _scene_object(scene, par["name"])
            if p is None or (par["type"] == "BONE" and (p.type != 'ARMATURE' or par["bone"] not in p.data.bones)):
                warnings.append("%s: parent %s%s not found, placed in world space"
                                % (spec["name"], par["name"], " › " + par["bone"] if par["bone"] else ""))
            else:
                e.parent = p
                e.parent_type = par["type"]
                if par["type"] == "BONE":
                    e.parent_bone = par["bone"]
                e.matrix_parent_inverse = mat(spec["matrix_parent_inverse"])
                parented = True
        e.rotation_mode = spec["rotation_mode"]
        for k in ("location", "rotation_euler", "rotation_quaternion", "rotation_axis_angle", "scale"):
            setattr(e, k, spec[k])
        if par and not parented:
            e.matrix_world = mat(spec["matrix_world"])
        e.constraints.clear()
        for d in spec.get("constraints", []):
            _apply_constraint(scene, e, d, warnings)
        if spec.get("action") and loaded_act.get(spec["action"]) is not None:
            act = loaded_act[spec["action"]]
            ad = e.animation_data_create()
            ad.action = act
            for sl in (act.slots if spec.get("slot") else []):
                if sl.identifier == spec["slot"]:
                    ad.action_slot = sl
                    break
        e.hide_viewport, e.hide_render = spec["hide_viewport"], spec["hide_render"]
        try:
            e.hide_set(spec["hidden"])
        except RuntimeError:
            pass


def export_sounds(scene, original, out_stem=None):
    """Write the package beside the original, or as <out_stem>_sounds.* when given."""
    blend_out, json_out = package_paths_for(out_stem if out_stem else original)
    speakers = [o for o in scene.objects if o.type == 'SPEAKER']
    relink_sounds(original)
    ids = set()
    spk = []
    warnings = []
    for o in speakers:
        p = o.parent
        parent = None
        if p is not None:
            if PROXY_ARM in p:
                parent = {"name": p[PROXY_ARM], "type": "BONE", "bone": p[PROXY_BONE]}
            else:
                parent = {"name": p.name, "type": "OBJECT", "bone": ""}
        ad = o.animation_data
        act = ad.action if ad else None
        if act:
            ids.add(act)
        if ad and len(ad.drivers):
            warnings.append("%s: drivers are not transferred" % o.name)
        if len(o.constraints):
            warnings.append("%s: constraints are not transferred" % o.name)
        ids.add(o.data)
        dad = o.data.animation_data
        spk.append({
            "name": o.name, "data": o.data.name,
            "data_action": dad.action.name if (dad and dad.action) else None,
            "parent": parent,
            "matrix_parent_inverse": _mat_flat(o.matrix_parent_inverse),
            "matrix_world": _mat_flat(o.matrix_world),
            "location": list(o.location), "rotation_mode": o.rotation_mode,
            "rotation_euler": list(o.rotation_euler),
            "rotation_quaternion": list(o.rotation_quaternion),
            "rotation_axis_angle": list(o.rotation_axis_angle),
            "scale": list(o.scale),
            "delta_location": list(o.delta_location),
            "delta_rotation_euler": list(o.delta_rotation_euler),
            "delta_rotation_quaternion": list(o.delta_rotation_quaternion),
            "delta_scale": list(o.delta_scale),
            "hide_viewport": o.hide_viewport, "hide_render": o.hide_render,
            "hidden": o.hide_get(),
            "collections": [c.name for c in o.users_collection],
            "action": act.name if act else None,
            "slot": ad.action_slot.identifier if (act and ad.action_slot) else None,
            # The speaker's sound strip lives on the object, which is made anew on import.
            "strip": _strip_spec(o),
        })

    empties = _empty_specs(scene, ids)
    strips = []
    for s in _top_strips(scene):
        d = {"name": s.name, "filepath": bpy.path.abspath(s.sound.filepath, library=s.sound.library),
             "sound_name": s.sound.name, "channel": s.channel, "frame_start": s.frame_start,
             "use_mono": s.sound.use_mono, "props": {}}
        for pn in STRIP_PROPS:
            if hasattr(s, pn):
                d["props"][pn] = getattr(s, pn)
        if s.sound.packed_file:
            ids.add(s.sound)   # packed audio travels in the .blend
            d["packed"] = True
        strips.append(d)
    names = {s["name"] for s in strips}
    fcs = []
    for fc in _scene_fcurves(scene):
        dp = fc.data_path
        if dp.startswith("sequence_editor.strips_all[\""):
            nm = dp.split("[\"", 1)[1].split("\"]", 1)[0]
            if nm in names:
                fcs.append({"data_path": dp, "index": fc.array_index, "keys": _kp_list(fc)})

    data = {
        "version": FORMAT_VERSION, "exported": time.strftime("%Y-%m-%d %H:%M:%S"),
        "scrub_file": bpy.data.filepath, "original": original,
        "speakers": spk, "empties": empties, "strips": strips, "strip_fcurves": fcs,
        "audio": {k: getattr(scene, k) for k in ("audio_volume", "audio_distance_model",
                                                 "audio_doppler_speed", "audio_doppler_factor")},
    }
    if ids:
        bpy.data.libraries.write(blend_out, ids, path_remap='RELATIVE_ALL', fake_user=True)
    elif os.path.exists(blend_out):
        os.remove(blend_out)
    with open(json_out, "w") as f:
        json.dump(data, f, indent=1)
    return json_out, len(spk), len(strips), warnings


# =========================================================================== IMPORT

def _scene_object(scene, name):
    for o in scene.objects:
        if o.name == name and o.library is None:
            return o
    return scene.objects.get(name)


def import_sounds(context, json_path, remove_missing=False):
    from mathutils import Matrix
    scene = context.scene
    with open(json_path) as f:
        data = json.load(f)
    blend_path = os.path.splitext(json_path)[0] + ".blend"
    warnings = []

    spk_specs = data["speakers"]
    loaded_spk, loaded_act = [], {}
    sounds_before = set(bpy.data.sounds)
    empty_specs = data.get("empties", [])
    act_names = sorted({s["action"] for s in spk_specs + empty_specs if s.get("action")})
    packed_sounds = sorted({s["sound_name"] for s in data["strips"] if s.get("packed")})
    loaded_snd = {}
    if os.path.exists(blend_path) and (spk_specs or packed_sounds or act_names):
        with bpy.data.libraries.load(blend_path, link=False) as (df, dt):
            dt.speakers = [s["data"] for s in spk_specs]
            dt.actions = list(act_names)
            dt.sounds = list(packed_sounds)
        loaded_spk = list(dt.speakers)
        loaded_act = dict(zip(act_names, dt.actions))
        loaded_snd = dict(zip(packed_sounds, dt.sounds))
    elif spk_specs:
        raise RuntimeError("Missing %s" % blend_path)

    # merge duplicate (unpacked) sounds into ones the file already has
    by_path = {}
    for snd in sounds_before:
        if not snd.packed_file and snd.library is None:
            by_path.setdefault(os.path.normcase(bpy.path.abspath(snd.filepath)), snd)
    for snd in list(set(bpy.data.sounds) - sounds_before):
        if snd.packed_file:
            continue
        old = by_path.get(os.path.normcase(bpy.path.abspath(snd.filepath)))
        if old is not None:
            snd.user_remap(old)
            bpy.data.sounds.remove(snd)

    fallback = None

    def fallback_coll():
        nonlocal fallback
        if fallback is None:
            fallback = bpy.data.collections.get("Sounds")
            if fallback is None or fallback.library:
                fallback = bpy.data.collections.new("Sounds")
                scene.collection.children.link(fallback)
        return fallback

    # Groups' empties first: speakers find their parent by name.
    _import_empties(scene, empty_specs, loaded_act, fallback_coll, warnings)

    names = set()
    for spec, sdata in zip(spk_specs, loaded_spk):
        names.add(spec["name"])
        colls = []
        old = bpy.data.objects.get(spec["name"])
        if old is not None and old.library is None:
            colls = [c for c in old.users_collection]
            od = old.data if old.type == 'SPEAKER' else None
            bpy.data.objects.remove(old)
            if od is not None and od.users == 0:
                bpy.data.speakers.remove(od)
        if not colls:
            for cn in spec["collections"]:
                c = bpy.data.collections.get(cn)
                if c is not None and c.library is None and c.name != BAKED_COLL:
                    colls.append(c)
        if not colls:
            colls = [fallback_coll()]
        if spec.get("strip"):
            # A speaker with a sound strip (only the operator makes one), given the imported data.
            ob = _fs_new_speaker(colls[0])
            spare = ob.data
            ob.data = sdata
            if spare is not None and spare.users == 0:
                bpy.data.speakers.remove(spare)
            ob.name = spec["name"]
            for c in colls[1:]:
                c.objects.link(ob)
            st = fs_sound_strip(ob)
            _fs_set_strip_range(st, spec["strip"]["frame_start"], spec["strip"]["frame_end"])
            st.name = spec["strip"].get("name", st.name)
            st.mute = bool(spec["strip"].get("mute", False))
        else:
            ob = bpy.data.objects.new(spec["name"], sdata)
            for c in colls:
                c.objects.link(ob)

        par = spec["parent"]
        parented = False
        if par:
            p = _scene_object(scene, par["name"])
            if p is None:
                warnings.append("%s: parent '%s' not found, placed in world space"
                                % (spec["name"], par["name"]))
            elif par["type"] == "BONE" and (p.type != 'ARMATURE' or par["bone"] not in p.data.bones):
                warnings.append("%s: bone '%s' not on '%s'" % (spec["name"], par["bone"], p.name))
            else:
                ob.parent = p
                if par["type"] == "BONE":
                    ob.parent_type = 'BONE'
                    ob.parent_bone = par["bone"]
                ob.matrix_parent_inverse = Matrix([spec["matrix_parent_inverse"][i * 4:i * 4 + 4]
                                                   for i in range(4)])
                parented = True
        ob.rotation_mode = spec["rotation_mode"]
        for k in ("location", "rotation_euler", "rotation_quaternion", "rotation_axis_angle",
                  "scale", "delta_location", "delta_rotation_euler",
                  "delta_rotation_quaternion", "delta_scale"):
            setattr(ob, k, spec[k])
        if par and not parented:
            ob.matrix_world = Matrix([spec["matrix_world"][i * 4:i * 4 + 4] for i in range(4)])
        ob.hide_viewport = spec["hide_viewport"]
        ob.hide_render = spec["hide_render"]
        if spec["action"]:
            act = loaded_act.get(spec["action"])
            if act is not None:
                ad = ob.animation_data_create()
                ad.action = act
                if spec["slot"]:
                    for sl in act.slots:
                        if sl.identifier == spec["slot"]:
                            ad.action_slot = sl
                            break
        try:
            ob.hide_set(spec["hidden"])
        except RuntimeError:
            pass

    if remove_missing:
        for o in [o for o in scene.objects if o.type == 'SPEAKER' and o.library is None]:
            if o.name not in names:
                bpy.data.objects.remove(o)

    # keep names stable across round trips: drop the replaced, now unused, old blocks
    def settle(coll, new_id, want):
        if new_id is None or new_id.name == want:
            return
        old = coll.get(want)
        if old is not None and old != new_id and old.library is None and old.users == 0:
            coll.remove(old)
        new_id.name = want
    for spec, sdata in zip(spk_specs, loaded_spk):
        settle(bpy.data.speakers, sdata, spec["data"])
        dad = sdata.animation_data if sdata else None
        if spec.get("data_action") and dad and dad.action:
            settle(bpy.data.actions, dad.action, spec["data_action"])
    for an, act in loaded_act.items():
        settle(bpy.data.actions, act, an)

    # --- sequencer
    se = scene.sequence_editor_create()
    strip_names = {s["name"] for s in data["strips"]}
    for s in list(se.strips):
        if s.type == 'SOUND' and (s.name in strip_names or remove_missing):
            se.strips.remove(s)
    # drop old fcurves of those strips
    ad = scene.animation_data
    if ad and ad.action:
        fcs = _scene_fcurves(scene)
        try:
            from bpy_extras import anim_utils
            cb = anim_utils.action_get_channelbag_for_slot(ad.action, ad.action_slot)
        except Exception:
            cb = None
        for fc in fcs:
            dp = fc.data_path
            if dp.startswith("sequence_editor.strips_all[\""):
                nm = dp.split("[\"", 1)[1].split("\"]", 1)[0]
                if nm in strip_names or (remove_missing and se.strips_all.get(nm) is None):
                    (cb.fcurves if cb else ad.action.fcurves).remove(fc)

    for d in data["strips"]:
        if d.get("packed") and d["sound_name"] in loaded_snd:
            # new_sound needs a real file: unpack next to the .blend, then use the packed sound
            snd = loaded_snd[d["sound_name"]]
            fp = bpy.path.abspath(snd.filepath)
            if not os.path.exists(fp):
                snd.unpack(method='WRITE_LOCAL')
                fp = bpy.path.abspath(snd.filepath)
            st = se.strips.new_sound(d["name"], fp, d["channel"], int(d["frame_start"]))
            old_snd = st.sound
            st.sound = snd
            if old_snd and old_snd.users == 0:
                bpy.data.sounds.remove(old_snd)
        else:
            if not os.path.exists(d["filepath"]):
                warnings.append("strip %s: missing file %s" % (d["name"], d["filepath"]))
                continue
            st = se.strips.new_sound(d["name"], d["filepath"], d["channel"], int(d["frame_start"]))
            # reuse an existing sound datablock for the same file
            p = os.path.normcase(d["filepath"])
            for snd in bpy.data.sounds:
                if snd != st.sound and not snd.packed_file and \
                        os.path.normcase(bpy.path.abspath(snd.filepath)) == p:
                    tmp = st.sound
                    st.sound = snd
                    if tmp.users == 0:
                        bpy.data.sounds.remove(tmp)
                    break
        st.name = d["name"]
        st.sound.use_mono = d["use_mono"]
        st.frame_start = d["frame_start"]
        for k, v in d["props"].items():
            if hasattr(st, k):
                try:
                    setattr(st, k, v)
                except (TypeError, AttributeError, ValueError):
                    pass
        st.channel = d["channel"]

    if data["strip_fcurves"]:
        ad = scene.animation_data_create()
        if ad.action is None:
            ad.action = bpy.data.actions.new(scene.name + "Action")
        for fd in data["strip_fcurves"]:
            fc = ad.action.fcurve_ensure_for_datablock(scene, fd["data_path"], index=fd["index"])
            fc.keyframe_points.clear()
            _kp_apply(fc, fd["keys"])

    for k, v in data.get("audio", {}).items():
        try:
            setattr(scene, k, v)
        except (TypeError, AttributeError, ValueError):
            pass
    return len(loaded_spk), len(data["strips"]), warnings


# =========================================================================== UI / OPS

_job = {"proc": None, "status": None, "scrub": None, "last": None, "log": None}


def _poll_job():
    st = _job["status"]
    if st and os.path.exists(st):
        try:
            with open(st) as f:
                _job["last"] = json.load(f)
        except (OSError, ValueError):
            pass
    proc = _job["proc"]
    for win in bpy.context.window_manager.windows:
        for area in win.screen.areas:
            if area.type == 'VIEW_3D':
                area.tag_redraw()
    if proc is not None and proc.poll() is not None:
        _job["proc"] = None
        last = _job["last"] or {}
        if last.get("state") != "done":
            _job["last"] = {"state": "error",
                            "msg": last.get("msg", "Build stopped (exit %s), see log" % proc.returncode)}
        return None
    return 2.0


class SSC_OT_create(bpy.types.Operator):
    """Save a copy of this file and bake it into a light scrub copy in a background Blender"""
    bl_idname = "sound_scrub.create"
    bl_label = "Create Scrub Copy"

    def execute(self, context):
        if _job["proc"] is not None:
            self.report({'ERROR'}, "A build is already running")
            return {'CANCELLED'}
        if not bpy.data.filepath:
            self.report({'ERROR'}, "Save the file first")
            return {'CANCELLED'}
        p = context.scene.sound_scrub
        scene = context.scene
        original = bpy.data.filepath
        scrub = scrub_path_for(original)
        stem = os.path.splitext(os.path.basename(scrub))[0]
        cache_dir_abs = os.path.join(os.path.dirname(scrub), stem + "_cache")
        os.makedirs(cache_dir_abs, exist_ok=True)
        status = os.path.join(cache_dir_abs, "build_status.json")
        log = os.path.join(cache_dir_abs, "build_log.txt")
        args_path = os.path.join(cache_dir_abs, "build_args.json")
        f0, f1 = (scene.frame_preview_start, scene.frame_preview_end) if (p.use_preview_range and scene.use_preview_range) \
            else (scene.frame_start, scene.frame_end)
        args = {
            "original": original, "scene": scene.name, "frame_start": f0, "frame_end": f1,
            "frame_step": p.frame_step, "max_subdiv": p.max_subdiv,
            "bone_patterns": p.bone_patterns, "cache_budget_gb": p.cache_budget_gb,
            "cache_dir": "//" + stem + "_cache", "status_path": status,
            "processes": p.processes,
        }
        with open(args_path, "w") as f:
            json.dump(args, f, indent=1)
        _status(status, state="running", msg="Saving copy")
        bpy.ops.wm.save_as_mainfile(filepath=scrub, copy=True, compress=False)
        cmd = [bpy.app.binary_path, "-b", "-y", scrub, "--python",
               os.path.abspath(__file__), "--", "--sound-scrub-build", args_path]
        logf = open(log, "w")
        flags = 0
        if sys.platform == "win32":
            flags = subprocess.BELOW_NORMAL_PRIORITY_CLASS | subprocess.CREATE_NO_WINDOW
        _job.update(proc=subprocess.Popen(cmd, stdout=logf, stderr=subprocess.STDOUT,
                                          creationflags=flags),
                    status=status, scrub=scrub, log=log, last=None)
        bpy.app.timers.register(_poll_job, first_interval=2.0)
        self.report({'INFO'}, "Baking scrub copy in background: " + scrub)
        return {'FINISHED'}


class SSC_OT_cancel(bpy.types.Operator):
    """Stop the background bake"""
    bl_idname = "sound_scrub.cancel"
    bl_label = "Stop Bake"

    def execute(self, context):
        if _job["proc"] is not None:
            if _job["status"]:
                try:  # the helper Blenders watch for this file
                    with open(os.path.join(os.path.dirname(_job["status"]), "cancel"), "w") as f:
                        f.write("stop")
                except OSError:
                    pass
            _job["proc"].kill()
        return {'FINISHED'}


class SSC_OT_open_scrub(bpy.types.Operator):
    """Open the scrub copy (this file must be saved first)"""
    bl_idname = "sound_scrub.open_scrub"
    bl_label = "Open Scrub Copy"

    def execute(self, context):
        if bpy.data.is_dirty:
            self.report({'ERROR'}, "This file has unsaved changes. Save it first")
            return {'CANCELLED'}
        path = find_scrub(bpy.data.filepath)
        if not path:
            self.report({'ERROR'}, "No scrub copy of this file yet")
            return {'CANCELLED'}
        bpy.ops.wm.open_mainfile(filepath=path)
        return {'FINISHED'}


# ---------------------------------------------------------------- RemoteRender

_rr = {"job": None, "last": None, "url": None}


def _rr_call(url, method="GET", body=None, timeout=10):
    import urllib.request
    data = json.dumps(body).encode() if body is not None else None
    req = urllib.request.Request(url, data=data, method=method,
                                 headers={"Content-Type": "application/json"} if data else {})
    with urllib.request.urlopen(req, timeout=timeout) as r:
        return json.loads(r.read().decode("utf-8") or "{}")


def _rr_poll():
    if not _rr["job"]:
        return None
    try:
        state = _rr_call(_rr["url"].rstrip("/") + "/api/state")
        job = next((j for j in state.get("jobs", []) if j["id"] == _rr["job"]), None)
    except Exception as e:
        _rr["last"] = {"state": "running", "msg": "RemoteRender not answering (%s)" % e}
        job = None
    if job is not None:
        b = job.get("bake") or {}
        st = {"done": "done", "failed": "error", "cancelled": "error"}.get(job["status"], "running")
        _rr["last"] = {"state": st, "msg": job.get("message") or job["status"],
                       "fps": b.get("fps"), "frames_done": b.get("frames_done"),
                       "frames_total": b.get("frames_total"), "machine": b.get("machine")}
        if st != "running":
            _rr["job"] = None
    for win in bpy.context.window_manager.windows:
        for area in win.screen.areas:
            if area.type == 'VIEW_3D':
                area.tag_redraw()
    return 3.0 if _rr["job"] else None


class SSC_OT_remote(bpy.types.Operator):
    """Bake the scrub copy on a RemoteRender machine (the controller must be running).
    The file must be saved: RemoteRender sends the file on disk"""
    bl_idname = "sound_scrub.remote"
    bl_label = "Bake on RemoteRender"

    def execute(self, context):
        if not bpy.data.filepath or bpy.data.is_dirty:
            self.report({'ERROR'}, "Save the file first: RemoteRender sends the saved file")
            return {'CANCELLED'}
        scene = context.scene
        p = scene.sound_scrub
        f0, f1 = (scene.frame_preview_start, scene.frame_preview_end)             if (p.use_preview_range and scene.use_preview_range) else (scene.frame_start, scene.frame_end)
        body = {"blend_path": bpy.data.filepath, "mode": "scrub",
                "name": os.path.splitext(os.path.basename(bpy.data.filepath))[0] + " scrub copy",
                "scrub": {"frame_step": p.frame_step, "max_subdiv": p.max_subdiv,
                          "bone_patterns": p.bone_patterns, "cache_budget_gb": p.cache_budget_gb,
                          "processes": p.remote_processes, "frame_start": f0, "frame_end": f1}}
        url = p.remote_url.rstrip("/")
        try:
            resp = _rr_call(url + "/api/bakes", "POST", body, timeout=30)
        except Exception as e:
            msg = getattr(e, "read", None)
            detail = ""
            if msg:
                try:
                    detail = json.loads(e.read().decode()).get("error", "")
                except Exception:
                    pass
            self.report({'ERROR'}, "RemoteRender: %s" % (detail or e))
            return {'CANCELLED'}
        _rr.update(job=resp.get("id"), url=url, last={"state": "running", "msg": "Queued on RemoteRender"})
        bpy.app.timers.register(_rr_poll, first_interval=1.0)
        self.report({'INFO'}, "Queued on RemoteRender")
        return {'FINISHED'}


_pending_import = {"json": None}


@persistent
def _auto_import(_dummy):
    path = _pending_import["json"]
    _pending_import["json"] = None
    if _auto_import in bpy.app.handlers.load_post:
        bpy.app.handlers.load_post.remove(_auto_import)
    if not path:
        return

    def later():
        try:
            n_s, n_t, warns = import_sounds(bpy.context, path,
                                            bpy.context.scene.sound_scrub.remove_missing)
            msg = "Imported %d speakers, %d sound strips" % (n_s, n_t)
            for w in warns:
                print("Sound Scrub:", w)
        except Exception as e:
            msg = "Sound import failed: %s" % e
        bpy.context.scene.sound_scrub.last_message = msg
        print("Sound Scrub:", msg)
        return None
    bpy.app.timers.register(later, first_interval=0.5)


class SSC_OT_export(bpy.types.Operator):
    """Write all speakers and sound strips of this scrub copy next to the original"""
    bl_idname = "sound_scrub.export"
    bl_label = "Export Sounds"

    go_back: BoolProperty(default=False)

    def execute(self, context):
        scene = context.scene
        original = scene.get(SRC_KEY)
        if not original:
            self.report({'ERROR'}, "This is not a scrub copy")
            return {'CANCELLED'}
        path, n_s, n_t, warns = export_sounds(scene, original)
        for w in warns:
            self.report({'WARNING'}, w)
        msg = "Exported %d speakers, %d strips" % (n_s, n_t)
        scene.sound_scrub.last_message = msg
        self.report({'INFO'}, msg + " -> " + path)
        if self.go_back:
            if not os.path.exists(original):
                self.report({'ERROR'}, "Original not found: " + original)
                return {'CANCELLED'}
            bpy.ops.wm.save_mainfile()
            _pending_import["json"] = path
            if _auto_import not in bpy.app.handlers.load_post:
                bpy.app.handlers.load_post.append(_auto_import)
            bpy.ops.wm.open_mainfile(filepath=original)
        return {'FINISHED'}


_blend_import = {"proc": None, "result": None, "src": None, "log": None}


def _import_msg(context, msg):
    context.scene.sound_scrub.last_message = msg
    print("Sound Scrub:", msg)


def _start_blend_import(context, blend_path):
    """Export the sounds of another .blend in a background Blender, then import them here."""
    import tempfile
    if _blend_import["proc"] is not None and _blend_import["proc"].poll() is None:
        raise RuntimeError("Already reading sounds from " + os.path.basename(_blend_import["src"]))
    work = tempfile.mkdtemp(prefix="sound_scrub_import_")
    stem = os.path.join(work, os.path.splitext(os.path.basename(blend_path))[0])
    args = {"export": True, "out_stem": stem, "result": os.path.join(work, "result.json")}
    apath = os.path.join(work, "args.json")
    with open(apath, "w") as f:
        json.dump(args, f)
    log = open(os.path.join(work, "export.log"), "w")
    cmd = [bpy.app.binary_path, "-b", "-y", "--factory-startup", blend_path, "--python",
           os.path.abspath(__file__), "--", "--sound-scrub-export", apath]
    flags = getattr(subprocess, "CREATE_NO_WINDOW", 0)
    _blend_import.update(proc=subprocess.Popen(cmd, stdout=log, stderr=subprocess.STDOUT,
                                               creationflags=flags),
                         result=args["result"], src=blend_path, log=log)
    remove_missing = context.scene.sound_scrub.remove_missing
    started = time.time()

    def poll():
        proc = _blend_import["proc"]
        if proc.poll() is None:
            _import_msg(bpy.context, "Reading sounds from %s... %ds"
                        % (os.path.basename(blend_path), time.time() - started))
            return 1.0
        _blend_import["log"].close()
        _blend_import["proc"] = None
        try:
            with open(_blend_import["result"]) as f:
                res = json.load(f)
        except (OSError, ValueError):
            res = {"ok": False, "error": "background Blender stopped (exit %s), see %s"
                   % (proc.returncode, _blend_import["log"].name)}
        if not res.get("ok"):
            _import_msg(bpy.context, "Sound import failed: " + res.get("error", "?"))
            return None
        try:
            n_s, n_t, warns = import_sounds(bpy.context, res["json"], remove_missing)
            for w in res.get("warnings", []) + warns:
                print("Sound Scrub:", w)
            _import_msg(bpy.context, "Imported %d speakers, %d sound strips from %s"
                        % (n_s, n_t, os.path.basename(blend_path)))
        except Exception as e:
            _import_msg(bpy.context, "Sound import failed: %s" % e)
        for a in bpy.context.screen.areas if bpy.context.screen else ():
            a.tag_redraw()
        return None
    bpy.app.timers.register(poll, first_interval=1.0)


class SSC_OT_import(bpy.types.Operator):
    """Bring speakers and sound strips into this file (replaces ones with the same name): from an
    exported *_sounds.json, or straight from another .blend such as a scrub copy"""
    bl_idname = "sound_scrub.import_sounds"
    bl_label = "Import Sounds"

    filepath: StringProperty(subtype='FILE_PATH')
    filter_glob: StringProperty(default="*_sounds.json;*.blend", options={'HIDDEN'})

    def invoke(self, context, event):
        if bpy.data.filepath:
            _, js = package_paths_for(bpy.data.filepath)
            if os.path.exists(js):
                self.filepath = js
                return self.execute(context)
        context.window_manager.fileselect_add(self)
        return {'RUNNING_MODAL'}

    def execute(self, context):
        path = bpy.path.abspath(self.filepath)
        if path.lower().endswith(".blend"):
            if os.path.normcase(os.path.abspath(path)) == os.path.normcase(bpy.data.filepath):
                self.report({'ERROR'}, "That is this file")
                return {'CANCELLED'}
            try:
                _start_blend_import(context, path)
            except Exception as e:
                self.report({'ERROR'}, str(e))
                return {'CANCELLED'}
            msg = "Reading sounds from %s in the background..." % os.path.basename(path)
            context.scene.sound_scrub.last_message = msg
            self.report({'INFO'}, msg)
            return {'FINISHED'}
        if not path.lower().endswith(".json"):
            self.report({'ERROR'}, "Pick a *_sounds.json export or a .blend")
            return {'CANCELLED'}
        try:
            n_s, n_t, warns = import_sounds(context, path,
                                            context.scene.sound_scrub.remove_missing)
        except Exception as e:
            self.report({'ERROR'}, str(e))
            return {'CANCELLED'}
        for w in warns:
            self.report({'WARNING'}, w)
        msg = "Imported %d speakers, %d sound strips" % (n_s, n_t)
        context.scene.sound_scrub.last_message = msg
        self.report({'INFO'}, msg)
        return {'FINISHED'}


class SSC_OT_parent_bone_empty(bpy.types.Operator):
    """Parent the selected speakers to the active bone empty (keeps their position)"""
    bl_idname = "sound_scrub.parent_to_active"
    bl_label = "Parent Speakers to Active"
    bl_options = {'REGISTER', 'UNDO'}

    @classmethod
    def poll(cls, context):
        return context.active_object is not None

    def execute(self, context):
        target = context.active_object
        n = 0
        for o in context.selected_objects:
            if o.type == 'SPEAKER' and o != target:
                mw = o.matrix_world.copy()
                o.parent = target
                o.parent_type = 'OBJECT'
                o.matrix_parent_inverse = target.matrix_world.inverted()
                o.matrix_world = mw
                n += 1
        self.report({'INFO'}, "Parented %d speakers to %s" % (n, target.name))
        return {'FINISHED'}


class SSC_OT_pick(bpy.types.Operator):
    """Change the list of objects to bake, or to leave out"""
    bl_idname = "sound_scrub.pick"
    bl_label = "Pick Objects"
    bl_options = {'REGISTER', 'UNDO'}

    which: StringProperty(default="only")    # "only" / "skip"
    action: StringProperty(default="SET")    # SET / ADD / CLEAR / SELECT

    @classmethod
    def description(cls, context, props):
        what = "bake only" if props.which == "only" else "leave out of the bake"
        return {
            'SET': "Make the selected objects the list to %s. A rig brings the meshes it "
                   "deforms and everything parented under it" % what,
            'ADD': "Add the selected objects to the list to %s" % what,
            'CLEAR': "Empty the list to %s" % what,
            'SELECT': "Select everything the list to %s covers" % what,
        }.get(props.action, cls.__doc__)

    def execute(self, context):
        scene = context.scene
        d = bake_set(scene)
        sel = [o.name for o in context.selected_objects]
        if self.action in {'SET', 'ADD'} and not sel:
            self.report({'ERROR'}, "Select the objects (or rigs) first")
            return {'CANCELLED'}
        if self.action == 'SELECT':
            fam = _family(d[self.which], list(context.view_layer.objects))
            for o in context.view_layer.objects:
                try:
                    o.select_set(o in fam)
                except RuntimeError:
                    pass
            self.report({'INFO'}, "%d objects" % len(fam))
            return {'FINISHED'}
        if self.action == 'SET':
            d[self.which] = sorted(sel)
        elif self.action == 'ADD':
            d[self.which] = sorted(set(d[self.which]) | set(sel))
        else:
            d[self.which] = []
        scene[BAKE_SET_KEY] = json.dumps(d)
        return {'FINISHED'}


def _sync_bake_set(self, context):
    sc = self.id_data
    d = bake_set(sc)
    d.update(rest=self.rest_mode, skip_sims=self.skip_sims, mods_off=self.mods_off,
             armature_only=self.armature_only)
    sc[BAKE_SET_KEY] = json.dumps(d)


class SSC_Props(bpy.types.PropertyGroup):
    rest_mode: EnumProperty(
        name="Rest of Scene", update=_sync_bake_set, default='FREEZE',
        items=[('FREEZE', "Frozen Still", "Everything not picked stays in the scrub copy as it "
                                          "looks on the first frame (no motion, not baked)"),
               ('DROP', "Left Out", "Everything not picked is left out of the scrub copy")])
    armature_only: BoolProperty(
        name="Armature Only", default=False, update=_sync_bake_set,
        description="On rigged meshes, bake the rig's deformation alone: smoothing, shrinkwrap, "
                    "displace, subdivision, geometry nodes, weight and simulation modifiers are "
                    "off while baking. Much faster, rougher looking. Modifiers that build the "
                    "mesh (mirror, mask, solidify) stay on")
    skip_sims: BoolProperty(name="Skip Simulations", default=False, update=_sync_bake_set,
                            description="Turn off cloth, soft body, particle, fluid and dynamic "
                                        "paint modifiers on the baked objects while baking")
    mods_off: StringProperty(name="Skip Modifiers", default="", update=_sync_bake_set,
                             description="Modifiers on the baked objects to turn off while baking: "
                                         "parts of their names, or types such as NODES (comma separated)")
    frame_step: IntProperty(name="Frame Step", default=1, min=1, max=10,
                            description="Bake every Nth frame (in-between frames are interpolated)")
    max_subdiv: IntProperty(name="Max Subdivision", default=0, min=0, max=6,
                            description="Subdivision level the meshes are frozen at")
    bone_patterns: StringProperty(name="Bone Empties", default="head, jaw",
                                  description="Deform bones whose names contain any of these get "
                                              "an empty to parent speakers to (comma separated)")
    cache_budget_gb: FloatProperty(name="Cache Budget (GB)", default=50.0, min=0.1,
                                   description="Largest deforming meshes beyond this are frozen")
    use_preview_range: BoolProperty(name="Preview Range Only", default=False)
    processes: IntProperty(name="Bake Processes", default=1, min=0, max=32,
                           description="Blenders baking side by side, each on a stretch of the "
                                       "animation (each needs the scene's memory). 0: automatic, "
                                       "by CPU threads and free memory")
    remote_processes: IntProperty(name="Remote Processes", default=0, min=0, max=64,
                                  description="Blenders side by side on the RemoteRender machine. "
                                              "0: automatic")
    remote_url: StringProperty(name="RemoteRender", default="http://127.0.0.1:8765",
                               description="Address of the RemoteRender controller on this computer")
    remove_missing: BoolProperty(name="Remove Missing", default=False,
                                 description="On import, delete speakers / sound strips that are "
                                             "not in the export")
    last_message: StringProperty()


def _draw_progress(layout, last):
    """Status of a bake: its message, and frames per second while it runs."""
    if not last:
        return
    icon = {'done': 'CHECKMARK', 'error': 'ERROR'}.get(last.get("state"), 'TIME')
    col = layout.column(align=True)
    for i, line in enumerate((last.get("msg") or "").splitlines()[:3]):
        col.label(text=line, icon=icon if i == 0 else 'BLANK1')
    fps, done, total = last.get("fps"), last.get("done", last.get("frames_done")),         last.get("total", last.get("frames_total"))
    if fps:
        col.label(text="%.1f frames/s%s" % (fps, "   %d / %d frames" % (done, total) if total else ""),
                  icon='TIME' if last.get("state") == "running" else 'BLANK1')
    if last.get("state") == "running" and total:
        try:
            col.progress(factor=min(1.0, (done or 0) / total), type='BAR',
                         text="%d%%" % (100 * (done or 0) / total))
        except (AttributeError, TypeError):
            pass


class SSC_PT_panel(bpy.types.Panel):
    bl_label = "Sound Scrub"
    bl_space_type = 'VIEW_3D'
    bl_region_type = 'UI'
    bl_category = "FoleyRec"

    def draw(self, context):
        lay = self.layout
        scene = context.scene
        p = scene.sound_scrub
        if is_scrub_copy(scene):
            box = lay.box()
            box.label(text="Scrub copy of:", icon='SOUND')
            box.label(text=os.path.basename(scene[SRC_KEY]))
            try:
                info = json.loads(scene.get("sound_scrub_info", "{}"))
                if info.get("frozen_over_budget"):
                    box.label(text="%d meshes frozen (cache budget)" % len(info["frozen_over_budget"]),
                              icon='INFO')
            except ValueError:
                pass
            col = lay.column(align=True)
            col.scale_y = 1.3
            op = col.operator("sound_scrub.export", text="Export Sounds & Return", icon='LOOP_BACK')
            op.go_back = True
            op = col.operator("sound_scrub.export", text="Export Sounds Only", icon='EXPORT')
            op.go_back = False
            lay.operator("sound_scrub.parent_to_active", icon='CONSTRAINT_BONE')
            lay.prop(p, "remove_missing")
            row = lay.row()
            row.prop(scene, "use_audio_scrub", text="Audio Scrubbing")
        else:
            col = lay.column(align=True)
            col.prop(p, "frame_step")
            col.prop(p, "max_subdiv")
            col.prop(p, "cache_budget_gb")
            col.prop(p, "use_preview_range")
            lay.prop(p, "bone_patterns")

            bs = bake_set(scene)
            box = lay.box()
            box.label(text="What to Bake", icon='RESTRICT_SELECT_OFF')
            for key, empty, title in (("only", "Everything visible", "Only"), ("skip", "Nothing left out", "Left out")):
                names = bs[key]
                col = box.column(align=True)
                if names:
                    col.label(text="%s: %s%s" % (title, ", ".join(names[:3]),
                                                 " +%d" % (len(names) - 3) if len(names) > 3 else ""))
                else:
                    col.label(text=empty)
                row = col.row(align=True)
                op = row.operator("sound_scrub.pick", text="Bake Only Selected" if key == "only" else "Leave Out Selected")
                op.which, op.action = key, 'SET'
                op = row.operator("sound_scrub.pick", text="", icon='ADD')
                op.which, op.action = key, 'ADD'
                sub = row.row(align=True)
                sub.enabled = bool(names)
                op = sub.operator("sound_scrub.pick", text="", icon='RESTRICT_SELECT_OFF')
                op.which, op.action = key, 'SELECT'
                op = sub.operator("sound_scrub.pick", text="", icon='X')
                op.which, op.action = key, 'CLEAR'
            if bs["only"]:
                box.prop(p, "rest_mode")
            box.prop(p, "armature_only")
            box.prop(p, "skip_sims")
            box.prop(p, "mods_off")

            box = lay.box()
            box.label(text="On this computer", icon='DESKTOP')
            box.prop(p, "processes")
            job_running = _job["proc"] is not None
            row = box.row()
            row.scale_y = 1.3
            row.enabled = not job_running
            row.operator("sound_scrub.create", icon='RENDER_ANIMATION')
            _draw_progress(box, _job["last"])
            if _job["last"] and _job["last"].get("state") == "error" and _job["log"]:
                box.label(text="Log: " + os.path.basename(_job["log"]))
            if job_running:
                box.operator("sound_scrub.cancel", icon='CANCEL')

            box = lay.box()
            box.label(text="On a RemoteRender machine", icon='NETWORK_DRIVE')
            box.prop(p, "remote_processes")
            box.prop(p, "remote_url", text="")
            row = box.row()
            row.scale_y = 1.3
            row.enabled = _rr["job"] is None
            row.operator("sound_scrub.remote", icon='URL')
            _draw_progress(box, _rr["last"])

            if bpy.data.filepath and find_scrub(bpy.data.filepath) and not job_running:
                lay.operator("sound_scrub.open_scrub", icon='FILE_BLEND')
            lay.separator()
            lay.operator("sound_scrub.import_sounds", icon='IMPORT')
            lay.prop(p, "remove_missing")
        if p.last_message:
            lay.label(text=p.last_message, icon='INFO')


classes = (SSC_Props, SSC_OT_pick, SSC_OT_create, SSC_OT_cancel, SSC_OT_open_scrub, SSC_OT_remote, SSC_OT_export,
           SSC_OT_import, SSC_OT_parent_bone_empty, SSC_PT_panel)


def register():
    for c in classes:
        bpy.utils.register_class(c)
    bpy.types.Scene.sound_scrub = bpy.props.PointerProperty(type=SSC_Props)
    if _on_load not in bpy.app.handlers.load_post:
        bpy.app.handlers.load_post.append(_on_load)
    fs_register()


def unregister():
    fs_unregister()
    if _auto_import in bpy.app.handlers.load_post:
        bpy.app.handlers.load_post.remove(_auto_import)
    if _on_load in bpy.app.handlers.load_post:
        bpy.app.handlers.load_post.remove(_on_load)
    del bpy.types.Scene.sound_scrub
    for c in reversed(classes):
        bpy.utils.unregister_class(c)


# =========================================================================== FOLEYSTUDIO LINK
# FoleyStudio Link: a companion to Sound Scrub
# --------------------------------------------
# FoleyStudio listens on 127.0.0.1 (port 7837 by default); "Connect" here links this Blender to it.
# One JSON object per line goes each way:
#
#   Blender -> FoleyStudio
#     hello    the file (and, for a scrub copy, its original), scene, frame rate and range
#     scene    what speakers can follow (bones and objects) and the speakers this scene has
#     frame    the current frame and whether playback runs
#     applied  after taking FoleyStudio's speakers: how many, and any warnings
#   FoleyStudio -> Blender
#     hello    the project
#     frame    go to this frame
#     play / pause
#     audio    {"in_blender": true}: play the sound here (speakers, in 3D); false: mute it here
#     speakers the speakers to have: id, name, sound file, start, length, volume, pitch, muted,
#              and the bone or object to follow
#     clear    remove FoleyStudio's speakers
#
# Works the same in an original file and in a Sound Scrub scrub copy. A bone is named by its rig
# and bone in both: in a scrub copy the rig is gone, so a speaker follows the empty Sound Scrub
# made for that bone (Bone Empties) and Export Sounds re-parents it to the real bone. Speakers
# made by FoleyStudio carry its id on their speaker data, which Export / Import Sounds keep, so
# they are found again in the original. The speaker's sound strip (its timing) does not survive
# that trip (it lives on the object), so its frames are kept on the data too and the strip is
# made again after a file is opened, while linked, or with "Repair Sound Strips".
#
# Speakers that follow nothing are parented to the scene camera: they play at full volume, as
# from the screen.



FS_ID = "foleystudio_id"            # on a speaker's data (and object): FoleyStudio's id for it
FS_PROJECT = "foleystudio_project"
FS_START, FS_END = "foleystudio_start", "foleystudio_end"   # on the data: the sound strip's frames
FS_FOLLOWS = "foleystudio_follows"   # on a group's empty: the "Follows" FoleyStudio last placed it by
DEFAULT_PORT = 7837
TICK = 1.0 / 60.0

_fs = {
    "sock": None, "inbox": None, "connected": False, "status": "Not connected",
    "frame": None, "playing": None,       # last frame / playing state sent or received
    "scene_fp": None, "scene_at": 0.0, "file": None,
    "use_audio": None,                    # the scene's own setting, given back on disconnect
    "applied": None, "project": "",
}


# --------------------------------------------------------------------------- connection

def _fs_send(msg):
    sock = _fs["sock"]
    if sock is None:
        return
    try:
        sock.sendall((json.dumps(msg) + "\n").encode("utf-8"))
    except OSError:
        _fs_drop("Connection lost")


def _fs_reader(sock, inbox):
    buf = b""
    try:
        while True:
            data = sock.recv(65536)
            if not data:
                break
            buf += data
            while b"\n" in buf:
                line, buf = buf.split(b"\n", 1)
                if line.strip():
                    try:
                        inbox.put(json.loads(line.decode("utf-8")))
                    except ValueError:
                        pass
    except OSError:
        pass
    inbox.put(None)   # closed


def fs_connect(port=DEFAULT_PORT):
    fs_disconnect()
    sock = socket.create_connection(("127.0.0.1", port), timeout=2.0)
    sock.settimeout(None)
    sock.setsockopt(socket.IPPROTO_TCP, socket.TCP_NODELAY, 1)
    _fs.update(sock=sock, inbox=queue.Queue(), connected=True, status="Connected",
               frame=None, playing=None, scene_fp=None, scene_at=0.0, file=None, applied=None)
    threading.Thread(target=_fs_reader, args=(sock, _fs["inbox"]), daemon=True).start()
    if not bpy.app.timers.is_registered(fs_tick):
        bpy.app.timers.register(fs_tick, first_interval=0.0, persistent=True)


def _fs_drop(status):
    sock = _fs["sock"]
    _fs.update(sock=None, connected=False, status=status)
    if sock is not None:
        try:
            sock.close()
        except OSError:
            pass
    scene = bpy.context.scene
    if scene is not None and _fs["use_audio"] is not None:
        scene.use_audio = _fs["use_audio"]
    _fs["use_audio"] = None
    _fs_redraw()


def fs_disconnect():
    if _fs["sock"] is not None:
        _fs_drop("Not connected")


def _fs_redraw():
    wm = bpy.context.window_manager
    for w in (wm.windows if wm else []):
        for a in w.screen.areas:
            if a.type == 'VIEW_3D':
                a.tag_redraw()


# --------------------------------------------------------------------------- what we tell

def _fs_fps(scene):
    return scene.render.fps / (scene.render.fps_base or 1.0)


def _fs_playing():
    wm = bpy.context.window_manager
    return any(w.screen.is_animation_playing for w in (wm.windows if wm else []))


def _fs_hello(scene):
    original = scene.get(SRC_KEY) or ""
    return {"type": "hello", "app": "blender", "version": ".".join(map(str, bpy.app.version)),
            "file": bpy.data.filepath, "original": original, "scrub_copy": bool(original),
            "scene": scene.name, "fps": _fs_fps(scene),
            "frame_start": scene.frame_start, "frame_end": scene.frame_end}


def fs_targets(scene):
    """Everything a speaker can follow: rig bones (or, in a scrub copy, the bone empties), and objects."""
    out, seen, proxies = [], set(), set()

    def add(obj_name, bone):
        if (obj_name, bone) not in seen:
            seen.add((obj_name, bone))
            out.append({"object": obj_name, "bone": bone})
    objects = sorted(scene.objects, key=lambda o: o.name)
    for o in objects:
        if PROXY_ARM in o.keys():
            add(str(o[PROXY_ARM]), str(o[PROXY_BONE]))
            proxies.add(o.name)
    for o in objects:
        if o.type == 'ARMATURE':
            for b in o.data.bones:
                add(o.name, b.name)
    for o in objects:
        if o.type != 'SPEAKER' and o.name not in proxies:
            add(o.name, "")
    return out


def fs_parent_of(o):
    p = o.parent
    if p is None:
        return None
    if PROXY_ARM in p.keys():
        return {"object": str(p[PROXY_ARM]), "bone": str(p[PROXY_BONE])}
    if o.parent_type == 'BONE':
        return {"object": p.name, "bone": o.parent_bone}
    return {"object": p.name, "bone": ""}


def fs_sound_strip(obj):
    anim = obj.animation_data
    if anim:
        for track in anim.nla_tracks:
            for strip in track.strips:
                if strip.type == 'SOUND':
                    return strip
    return None


def fs_speakers(scene):
    out = []
    for o in sorted(scene.objects, key=lambda o: o.name):
        if o.type != 'SPEAKER':
            continue
        strip = fs_sound_strip(o)
        snd = o.data.sound
        out.append({"name": o.name, "parent": fs_parent_of(o),
                    "sound": os.path.basename(snd.filepath) if snd else "",
                    "frame": strip.frame_start if strip else None,
                    "managed": FS_ID in o.data.keys(), "muted": o.data.muted})
    return out


def fs_scene_message(scene):
    return {"type": "scene", "fps": _fs_fps(scene), "targets": fs_targets(scene), "speakers": fs_speakers(scene)}


# --------------------------------------------------------------------------- speakers from FoleyStudio

def _fs_collection(scene, project):
    name = "FoleyStudio: %s" % project
    coll = bpy.data.collections.get(name)
    if coll is None or coll.library is not None:
        coll = bpy.data.collections.new(name)
    if coll not in scene.collection.children_recursive:
        scene.collection.children.link(coll)
    return coll


def _fs_new_speaker(coll):
    """A speaker with its NLA sound strip (only the operator makes one), made in a scene of its
    own so the open scene's mode and selection are left alone."""
    tmp = bpy.data.scenes.new("FoleyStudio temp")
    try:
        vl = tmp.view_layers[0]
        with bpy.context.temp_override(scene=tmp, view_layer=vl, object=None, active_object=None, edit_object=None):
            bpy.ops.object.speaker_add(location=(0.0, 0.0, 0.0))
        obj = vl.objects.active or next(o for o in tmp.objects if o.type == 'SPEAKER')
        coll.objects.link(obj)
        tmp.collection.objects.unlink(obj)
    finally:
        bpy.data.scenes.remove(tmp)
    return obj


def _fs_set_strip_range(strip, start, end):
    # Never let start pass end on the way: order the two writes by direction of travel.
    if start >= strip.frame_end:
        strip.frame_end = end
        strip.frame_start = start
    else:
        strip.frame_start = start
        strip.frame_end = end


def _fs_resolve(scene, attach, warnings, name):
    """(parent object, 'BONE' or 'OBJECT', bone name) for what a speaker follows."""
    if attach:
        obj_name, bone = attach.get("object", ""), attach.get("bone", "")
        obj = scene.objects.get(obj_name)
        if bone:
            if obj is not None and obj.type == 'ARMATURE' and bone in obj.data.bones:
                return obj, 'BONE', bone
            for p in scene.objects:   # a scrub copy: the empty that follows that bone
                if p.get(PROXY_ARM) == obj_name and p.get(PROXY_BONE) == bone:
                    return p, 'OBJECT', ""
            warnings.append("%s: bone %s › %s is not in this scene%s" % (
                name, obj_name, bone, " (add it to Sound Scrub's Bone Empties and bake again)" if scene.get(SRC_KEY) else ""))
        elif obj is not None:
            return obj, 'OBJECT', ""
        else:
            warnings.append("%s: object %s is not in this scene" % (name, obj_name))
    if scene.camera is not None:
        return scene.camera, 'OBJECT', ""
    return None, 'OBJECT', ""


def _fs_place(o, parent, kind, bone):
    """Attach a speaker; left alone if it already follows that (it may have been nudged by hand)."""
    same = o.parent == parent and (o.parent_type == kind or parent is None) and (kind != 'BONE' or o.parent_bone == bone)
    if same:
        return
    o.parent = parent
    if parent is None:
        o.location = (0.0, 0.0, 0.0)
        return
    o.parent_type = kind
    if kind == 'BONE':
        o.parent_bone = bone
    o.matrix_parent_inverse.identity()
    # A bone's child sits at its tail: step back to the head.
    o.location = (0.0, -parent.data.bones[bone].length, 0.0) if kind == 'BONE' else (0.0, 0.0, 0.0)


def _fs_attach_to(o, parent, kind, bone):
    """Puts `o` on `parent` (a bone's head, or an object's origin), or in the world."""
    o.parent = parent
    if parent is None:
        return
    o.parent_type = kind
    if kind == 'BONE':
        o.parent_bone = bone
    o.matrix_parent_inverse.identity()
    o.location = (0.0, -parent.data.bones[bone].length, 0.0) if kind == 'BONE' else (0.0, 0.0, 0.0)


def _fs_group_empties(scene, msg, project_id, collection, warnings):
    """An empty per event group (the FoleyRec importer's, when there is one), named and coloured
    after the group. Its speakers are its children, so fixing the empty to something, or giving it
    constraints, takes them all along. FoleyStudio places an empty when it makes it and when the
    group's "Follows" changes there; otherwise the empty is left exactly as it is."""
    found = {}
    for o in scene.objects:
        if o.type == 'EMPTY' and o.library is None and o.get(FR_PROJECT) == project_id and FR_GROUP in o.keys():
            found.setdefault(str(o[FR_GROUP]), o)
    empties = {}
    for g in msg.get("groups", []):
        gid, name = str(g.get("id") or ""), str(g.get("name") or "Group").strip() or "Group"
        if not gid:
            continue
        e = found.get(gid)
        new = e is None
        if new:
            e = bpy.data.objects.new(name, None)
            e.empty_display_type = 'SPHERE'
            e.empty_display_size = 0.25
            collection().objects.link(e)
            e[FR_PROJECT], e[FR_GROUP] = project_id, gid
        if e.name != name:
            e.name = name
        color = g.get("color", "")
        if isinstance(color, str) and len(color) == 7:
            e.color = tuple(int(color[i:i + 2], 16) / 255.0 for i in (1, 3, 5)) + (1.0,)
        follows = json.dumps(g.get("parent") or None, sort_keys=True)
        if new or e.get(FS_FOLLOWS) != follows:
            parent, kind, bone = _fs_resolve(scene, g.get("parent"), warnings, name)
            _fs_attach_to(e, parent, kind, bone)
            e[FS_FOLLOWS] = follows
        empties[gid] = e
    gone = [e for gid, e in found.items() if gid not in empties]
    return empties, gone


def _fs_managed(project_id):
    found = {}
    for o in bpy.data.objects:
        if o.type == 'SPEAKER' and o.library is None and o.data is not None and FS_ID in o.data.keys() \
                and o.data.get(FS_PROJECT) == project_id:
            found.setdefault(o.data[FS_ID], o)
    return found


def fs_apply_speakers(scene, msg):
    """Makes the scene's FoleyStudio speakers match `msg`. Returns (count, warnings)."""
    project = str(msg.get("project") or "FoleyStudio")
    project_id = str(msg.get("project_id") or project)
    video_start = float(msg.get("video_start_frame") or 0)
    fps = _fs_fps(scene)
    warnings = []
    existing = _fs_managed(project_id)
    coll = None

    def collection():
        nonlocal coll
        coll = coll or _fs_collection(scene, project)
        return coll
    empties, gone_empties = _fs_group_empties(scene, msg, project_id, collection, warnings)
    keep = set()
    for it in msg.get("items", []):
        fid, name = str(it["id"]), str(it.get("name") or "Sound")
        path = it.get("file", "")
        if not os.path.isfile(path):
            warnings.append("%s: missing file %s" % (name, path))
            continue
        o = existing.get(fid)
        strip = fs_sound_strip(o) if o is not None else None
        if o is None or strip is None or o.name not in scene.objects:
            if o is not None:
                data = o.data
                bpy.data.objects.remove(o)
                if data is not None and data.users == 0:
                    bpy.data.speakers.remove(data)
            o = _fs_new_speaker(collection())
            strip = fs_sound_strip(o)
        for ident in (o, o.data):
            ident[FS_ID] = fid
            ident[FS_PROJECT] = project_id
        # As the FoleyRec importer marks its speakers: one project, whether imported or live.
        gid = str(it.get("group_id") or "")
        o[FR_PROJECT], o[FR_TAKE] = project_id, fid
        if gid:
            o[FR_GROUP] = gid
        elif FR_GROUP in o.keys():
            del o[FR_GROUP]
        if o.name != name:
            o.name = name
        o.data.name = name
        sound = bpy.data.sounds.load(path, check_existing=True)
        if o.data.sound != sound:
            changed_sound = o.data.sound is not None
            o.data.sound = sound
            if changed_sound:
                # A new file (a changed mix, a re-trimmed sound): a new speaker object, or it stays silent.
                o = _fs_rebuild(o, scene)
                strip = fs_sound_strip(o)
                existing[fid] = o
        o.data.volume = max(0.0, min(1.0, float(it.get("volume", 1.0))))
        o.data.pitch = max(0.1, min(10.0, float(it.get("pitch", 1.0))))
        o.data.muted = bool(it.get("muted", False))
        start = video_start + float(it.get("start_s", 0.0)) * fps
        if abs(start - round(start)) * 1000.0 / fps < 1.0:   # within a millisecond of a frame
            start = float(round(start))
        end = start + max(1.0, float(it.get("duration_s", 0.0)) * fps)
        _fs_set_strip_range(strip, start, end)
        strip.name = name
        o.data[FS_START], o.data[FS_END] = start, end
        color = it.get("color", "")
        if isinstance(color, str) and len(color) == 7:
            o.color = tuple(int(color[i:i + 2], 16) / 255.0 for i in (1, 3, 5)) + (1.0,)
        # Its own "Follows", else its group's empty, else (no group) the camera.
        if it.get("parent") or gid not in empties:
            parent, kind, bone = _fs_resolve(scene, it.get("parent"), warnings, name)
        else:
            parent, kind, bone = empties[gid], 'OBJECT', ""
        _fs_place(o, parent, kind, bone)
        keep.add(fid)
    for fid, o in existing.items():
        if fid not in keep:
            data = o.data
            bpy.data.objects.remove(o)
            if data is not None and data.users == 0:
                bpy.data.speakers.remove(data)
    # The empty of a group gone in FoleyStudio goes too, unless something of yours hangs on it.
    for e in gone_empties:
        if not e.children:
            bpy.data.objects.remove(e)
    _fs["project"] = project
    return len(keep), warnings


def fs_missing_strips(scene):
    return [o for o in scene.objects if o.type == 'SPEAKER' and o.library is None and o.data is not None
            and FS_ID in o.data.keys() and FS_START in o.data.keys() and fs_sound_strip(o) is None]


def _fs_rebuild(old, scene):
    """A new speaker object (with its own sound strip) in place of `old`: the same speaker data,
    name, collections, parent, place, marks, colour and animation. Needed when the strip is gone,
    and when the sound changes: Blender plays a speaker's sound as it was when the strip was
    made, so after a change of sound the old object stays silent."""
    colls = list(old.users_collection) or [scene.collection]
    new = _fs_new_speaker(colls[0])
    for c in colls[1:]:
        c.objects.link(new)
    spare = new.data
    new.data = old.data
    if spare.users == 0:
        bpy.data.speakers.remove(spare)
    for k in old.keys():
        new[k] = old[k]
    new.parent, new.parent_type = old.parent, old.parent_type
    if old.parent_type == 'BONE':
        new.parent_bone = old.parent_bone
    new.matrix_parent_inverse = old.matrix_parent_inverse.copy()
    new.matrix_basis = old.matrix_basis.copy()
    new.color = old.color
    if old.animation_data and old.animation_data.action:
        new.animation_data_create().action = old.animation_data.action
    before = fs_sound_strip(old)
    name = old.name
    bpy.data.objects.remove(old)
    new.name = name
    strip = fs_sound_strip(new)
    if before is not None:
        _fs_set_strip_range(strip, before.frame_start, before.frame_end)
        strip.mute = before.mute
    strip.name = name
    return new


def fs_repair_strips(scene):
    """FoleyStudio's speakers that lost their sound strip (e.g. through Sound Scrub's Export /
    Import Sounds) get a new one, at the frames kept on their data. Returns how many."""
    n = 0
    for old in fs_missing_strips(scene):
        new = _fs_rebuild(old, scene)
        _fs_set_strip_range(fs_sound_strip(new), float(new.data[FS_START]), float(new.data[FS_END]))
        n += 1
    return n


def fs_clear_speakers(project_id=None):
    n = 0
    for o in [o for o in bpy.data.objects if o.type == 'SPEAKER' and o.library is None and o.data is not None
              and FS_ID in o.data.keys() and (project_id is None or o.data.get(FS_PROJECT) == project_id)]:
        data = o.data
        bpy.data.objects.remove(o)
        if data.users == 0:
            bpy.data.speakers.remove(data)
        n += 1
    for e in [e for e in bpy.data.objects if e.type == 'EMPTY' and e.library is None and FS_FOLLOWS in e.keys()
              and not e.children and (project_id is None or e.get(FR_PROJECT) == project_id)]:
        bpy.data.objects.remove(e)
    for c in [c for c in bpy.data.collections if c.name.startswith("FoleyStudio: ") and not c.objects and c.library is None]:
        bpy.data.collections.remove(c)
    return n


# --------------------------------------------------------------------------- transport

def _fs_ui_override():
    wm = bpy.context.window_manager
    for w in (wm.windows if wm else []):
        for a in w.screen.areas:
            if a.type in {'VIEW_3D', 'DOPESHEET_EDITOR', 'TIMELINE', 'SEQUENCE_EDITOR', 'GRAPH_EDITOR', 'NLA_EDITOR'}:
                region = next((r for r in a.regions if r.type == 'WINDOW'), None)
                return dict(window=w, screen=w.screen, area=a, region=region)
    return None


def _fs_play(on):
    if _fs_playing() == on:
        return
    ov = _fs_ui_override()
    if ov is None:
        return
    with bpy.context.temp_override(**ov):
        if on:
            bpy.ops.screen.animation_play()
        else:
            bpy.ops.screen.animation_cancel(restore_frame=False)


def fs_handle(scene, msg):
    kind = msg.get("type")
    if kind == "frame":
        f = int(msg.get("frame", scene.frame_current))
        _fs["frame"] = f
        if scene.frame_current != f:
            scene.frame_current = f
    elif kind == "play":
        _fs_play(True)    # the tick tells FoleyStudio that it plays now
    elif kind == "pause":
        _fs_play(False)
    elif kind == "audio":
        if _fs["use_audio"] is None:
            _fs["use_audio"] = scene.use_audio
        scene.use_audio = bool(msg.get("in_blender"))
    elif kind == "speakers":
        n, warnings = fs_apply_speakers(scene, msg)
        _fs["applied"] = (n, warnings)
        _fs_send({"type": "applied", "speakers": n, "warnings": warnings})
        _fs["scene_fp"] = None   # tell FoleyStudio about the new speakers
    elif kind == "clear":
        fs_clear_speakers()
        _fs["scene_fp"] = None
    elif kind == "hello":
        _fs["project"] = str(msg.get("project") or "")
        _fs["status"] = "Connected to FoleyStudio%s" % (": " + _fs["project"] if _fs["project"] else "")


def fs_tick(now=None):
    """Runs on Blender's main thread: takes FoleyStudio's messages, tells it what changed here."""
    import time
    if not _fs["connected"]:
        return None
    scene = bpy.context.scene
    if scene is None:
        return TICK
    inbox = _fs["inbox"]
    for _ in range(500):
        try:
            msg = inbox.get_nowait()
        except queue.Empty:
            break
        if msg is None:
            _fs_drop("FoleyStudio closed the link")
            return None
        try:
            fs_handle(scene, msg)
        except Exception as e:   # never let one message stop the link
            print("FoleyStudio Link:", e)
            _fs_send({"type": "applied", "speakers": 0, "warnings": [str(e)]})
        if not _fs["connected"]:
            return None
    if fs_missing_strips(scene):
        fs_repair_strips(scene)
        _fs["scene_fp"] = None
    # A file was opened (or saved under another name): say hello again.
    if _fs["file"] != bpy.data.filepath:
        _fs["file"] = bpy.data.filepath
        _fs_send(_fs_hello(scene))
        _fs["scene_fp"] = None
    f, playing = scene.frame_current, _fs_playing()
    if f != _fs["frame"] or playing != _fs["playing"]:
        _fs["frame"], _fs["playing"] = f, playing
        _fs_send({"type": "frame", "frame": f, "playing": playing})
    t = time.monotonic() if now is None else now
    if _fs["scene_fp"] is None or t - _fs["scene_at"] > 1.0:
        _fs["scene_at"] = t
        msg = fs_scene_message(scene)
        fp = json.dumps(msg, sort_keys=True)
        if fp != _fs["scene_fp"]:
            _fs["scene_fp"] = fp
            _fs_send(msg)
    return TICK


def _fs_repair_later():
    scene = bpy.context.scene
    if scene is not None and fs_missing_strips(scene):
        n = fs_repair_strips(scene)
        print("FoleyStudio Link: made %d sound strips again" % n)
    return None


@bpy.app.handlers.persistent
def _fs_on_load(_dummy):
    # Sound Scrub imports its sounds half a second after opening the original: look after that.
    for delay in (0.2, 1.5, 4.0):
        bpy.app.timers.register(_fs_repair_later, first_interval=delay)


# --------------------------------------------------------------------------- UI

class FSL_OT_connect(bpy.types.Operator):
    """Link this Blender with FoleyStudio (it must be running)"""
    bl_idname = "foleystudio.connect"
    bl_label = "Connect to FoleyStudio"

    def execute(self, context):
        port = context.window_manager.foleystudio_port
        try:
            fs_connect(port)
        except OSError as e:
            _fs["status"] = "FoleyStudio not found on port %d" % port
            self.report({'ERROR'}, "FoleyStudio is not listening on port %d (%s). Is it running?" % (port, e))
            return {'CANCELLED'}
        return {'FINISHED'}


class FSL_OT_disconnect(bpy.types.Operator):
    """End the link with FoleyStudio"""
    bl_idname = "foleystudio.disconnect"
    bl_label = "Disconnect"

    def execute(self, context):
        fs_disconnect()
        return {'FINISHED'}


class FSL_OT_clear(bpy.types.Operator):
    """Delete the speakers FoleyStudio made in this file (your own speakers stay)"""
    bl_idname = "foleystudio.clear"
    bl_label = "Remove FoleyStudio Speakers"
    bl_options = {'REGISTER', 'UNDO'}

    def execute(self, context):
        n = fs_clear_speakers()
        _fs["scene_fp"] = None
        self.report({'INFO'}, "Removed %d speakers" % n)
        return {'FINISHED'}


class FSL_OT_repair(bpy.types.Operator):
    """Give FoleyStudio's speakers that lost their sound strip (through Export / Import Sounds) a new one"""
    bl_idname = "foleystudio.repair"
    bl_label = "Repair Sound Strips"
    bl_options = {'REGISTER', 'UNDO'}

    def execute(self, context):
        n = fs_repair_strips(context.scene)
        self.report({'INFO'}, "Made %d sound strips again" % n)
        return {'FINISHED'}


class FSL_PT_panel(bpy.types.Panel):
    bl_label = "FoleyStudio"
    bl_space_type = 'VIEW_3D'
    bl_region_type = 'UI'
    bl_category = "FoleyRec"
    bl_parent_id = "SSC_PT_panel"

    def draw_header(self, context):
        self.layout.label(text="", icon='LINKED' if _fs["connected"] else 'UNLINKED')

    def draw(self, context):
        lay = self.layout
        if _fs["connected"]:
            lay.label(text=_fs["status"], icon='CHECKMARK')
            scene = context.scene
            lay.label(text="Sound plays %s" % ("here, in 3D" if scene.use_audio else "in FoleyStudio"),
                      icon='SPEAKER' if scene.use_audio else 'MUTE_IPO_OFF')
            if _fs["applied"]:
                n, warnings = _fs["applied"]
                lay.label(text="%d speakers from FoleyStudio" % n, icon='OUTLINER_OB_SPEAKER')
                for w in warnings[:4]:
                    lay.label(text=w, icon='ERROR')
            lay.operator("foleystudio.disconnect", icon='UNLINKED')
        else:
            row = lay.row(align=True)
            row.prop(context.window_manager, "foleystudio_port", text="Port")
            row.operator("foleystudio.connect", text="Connect", icon='LINKED')
            if _fs["status"] != "Not connected":
                lay.label(text=_fs["status"], icon='INFO')
        lost = len(fs_missing_strips(context.scene))
        if lost:
            lay.operator("foleystudio.repair", text="Repair %d Sound Strips" % lost, icon='ERROR')
        lay.operator("foleystudio.clear", icon='TRASH')


fs_classes = (FSL_OT_connect, FSL_OT_disconnect, FSL_OT_clear, FSL_OT_repair, FSL_PT_panel)


def fs_register():
    for c in fs_classes:
        bpy.utils.register_class(c)
    bpy.types.WindowManager.foleystudio_port = IntProperty(
        name="Port", default=DEFAULT_PORT, min=1024, max=65535,
        description="The port FoleyStudio listens on (shown in its Blender menu)")
    if _fs_on_load not in bpy.app.handlers.load_post:
        bpy.app.handlers.load_post.append(_fs_on_load)


def fs_unregister():
    fs_disconnect()
    if _fs_on_load in bpy.app.handlers.load_post:
        bpy.app.handlers.load_post.remove(_fs_on_load)
    if bpy.app.timers.is_registered(fs_tick):
        bpy.app.timers.unregister(fs_tick)
    del bpy.types.WindowManager.foleystudio_port
    for c in reversed(fs_classes):
        bpy.utils.unregister_class(c)


if __name__ == "__main__":
    for _flag, _run in (("--sound-scrub-build", run_build), ("--sound-scrub-chunk", run_chunk),
                        ("--sound-scrub-export", run_export)):
        if _flag in sys.argv:
            with open(sys.argv[sys.argv.index(_flag) + 1]) as _f:
                _run(json.load(_f))
