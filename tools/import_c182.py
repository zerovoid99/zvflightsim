"""Convert the Sketchfab "Cessna 182 Skylane" by VTX into the sim's model.

Source: https://sketchfab.com/3d-models/cessna-182-skylane-2dde31b1aa8f484f96bb7ee9d9c5ad26
Licence: CC BY-NC-SA 4.0 (the output is a derivative under the same licence).

    python tools/import_c182.py <cessna_182_skylane.glb> assets/aircraft/c182/c182.glb

What it does:
- The source is a skinned game rig in which every vertex follows exactly one
  bone. Each bone becomes a plain node and each mesh is split per bone and
  re-expressed in that bone's frame, so parts move and hide like ordinary
  nodes (control surfaces, propeller blades).
- Moves it into the sim's model frame: glTF axes with +Z forward, origin at
  the JSBSim CG, wheels on the JSBSim gear contact points, scaled to the real
  11.0 m span.
- Drops the collision meshes and the remove-before-flight covers, and adds a
  translucent propeller disc shown at speed.
- Scales textures down to at most 2048 px and stores opaque ones as JPEG.

Needs numpy and Pillow.
"""

import io
import json
import math
import re
import struct
import sys

import numpy as np
from PIL import Image

# Real C182 wingspan 11.0 m over the model's 10.15 m.
SCALE = 1.084
# Model frame offset (glTF axes, metres), so that the main wheels sit on the
# JSBSim C172P contact points: 0.437 m behind and 1.321 m below the CG.
OFFSET = (0.0, -0.031, -0.682)
MAX_TEXTURE = 2048
JPEG_QUALITY = 90

# Bones worth a stable name; the rest keep theirs without the export suffix.
NAMES = {
    "chassis": "Airframe",
    "prop_1": "Propeller",
    "prop_1_slow": "PropBlades",
    "aileron_l": "AileronLeft",
    "aileron_r": "AileronRight",
    "elevator_l": "ElevatorLeft",
    "elevator_r": "ElevatorRight",
    "rudder": "Rudder",
    "gear_door_rl1": "FlapLeft",
    "gear_door_rr1": "FlapRight",
    "steeringwheel": "Yoke",
    "steering": "NoseSteering",
}


def strip_suffix(name):
    return re.sub(r"_\d+$", "", name)


class Source:
    def __init__(self, path):
        b = open(path, "rb").read()
        n = struct.unpack_from("<I", b, 12)[0]
        self.j = json.loads(b[20 : 20 + n])
        self.b = b
        self.bin0 = 20 + n + 8
        self.nodes = self.j["nodes"]
        self.parent = {c: i for i, nd in enumerate(self.nodes) for c in nd.get("children", [])}

    def local(self, i):
        nd = self.nodes[i]
        if "matrix" in nd:
            return np.array(nd["matrix"], dtype=float).reshape(4, 4).T
        m = np.eye(4)
        m[:3, :3] = quat_matrix(nd.get("rotation", [0, 0, 0, 1])) * np.array(nd.get("scale", [1, 1, 1]))
        m[:3, 3] = nd.get("translation", [0, 0, 0])
        return m

    def glob(self, i):
        m = self.local(i)
        while i in self.parent:
            i = self.parent[i]
            m = self.local(i) @ m
        return m

    def accessor(self, i):
        a = self.j["accessors"][i]
        bv = self.j["bufferViews"][a["bufferView"]]
        off = self.bin0 + bv.get("byteOffset", 0) + a.get("byteOffset", 0)
        dt = np.dtype({5126: "<f4", 5125: "<u4", 5123: "<u2", 5121: "u1"}[a["componentType"]])
        ncomp = {"SCALAR": 1, "VEC2": 2, "VEC3": 3, "VEC4": 4, "MAT4": 16}[a["type"]]
        stride = bv.get("byteStride")
        if stride and stride != dt.itemsize * ncomp:
            raw = np.frombuffer(self.b, np.uint8, stride * a["count"], off).reshape(a["count"], stride)
            out = raw[:, : dt.itemsize * ncomp].copy().view(dt).reshape(a["count"], ncomp)
        else:
            out = np.frombuffer(self.b, dt, a["count"] * ncomp, off).reshape(a["count"], ncomp)
        if a.get("normalized") and dt.kind == "u":
            out = out / np.iinfo(dt).max
        return out

    def image_bytes(self, i):
        bv = self.j["bufferViews"][self.j["images"][i]["bufferView"]]
        off = self.bin0 + bv.get("byteOffset", 0)
        return self.b[off : off + bv["byteLength"]]


def quat_matrix(q):
    x, y, z, w = q
    return np.array(
        [
            [1 - 2 * (y * y + z * z), 2 * (x * y - z * w), 2 * (x * z + y * w)],
            [2 * (x * y + z * w), 1 - 2 * (x * x + z * z), 2 * (y * z - x * w)],
            [2 * (x * z - y * w), 2 * (y * z + x * w), 1 - 2 * (x * x + y * y)],
        ]
    )


def matrix_quat(r):
    # Shepperd's method on an orthonormal matrix.
    t = np.trace(r)
    if t > 0:
        s = math.sqrt(t + 1.0) * 2
        q = [(r[2, 1] - r[1, 2]) / s, (r[0, 2] - r[2, 0]) / s, (r[1, 0] - r[0, 1]) / s, 0.25 * s]
    elif r[0, 0] > r[1, 1] and r[0, 0] > r[2, 2]:
        s = math.sqrt(1.0 + r[0, 0] - r[1, 1] - r[2, 2]) * 2
        q = [0.25 * s, (r[0, 1] + r[1, 0]) / s, (r[0, 2] + r[2, 0]) / s, (r[2, 1] - r[1, 2]) / s]
    elif r[1, 1] > r[2, 2]:
        s = math.sqrt(1.0 + r[1, 1] - r[0, 0] - r[2, 2]) * 2
        q = [(r[0, 1] + r[1, 0]) / s, 0.25 * s, (r[1, 2] + r[2, 1]) / s, (r[0, 2] - r[2, 0]) / s]
    else:
        s = math.sqrt(1.0 + r[2, 2] - r[0, 0] - r[1, 1]) * 2
        q = [(r[0, 2] + r[2, 0]) / s, (r[1, 2] + r[2, 1]) / s, 0.25 * s, (r[1, 0] - r[0, 1]) / s]
    q = np.array(q)
    return (q / np.linalg.norm(q)).tolist()


def rigid(m):
    """Splits a similarity transform into a rotation+translation matrix."""
    u, _, vt = np.linalg.svd(m[:3, :3])
    r = np.eye(4)
    r[:3, :3] = u @ vt
    r[:3, 3] = m[:3, 3]
    return r


class Writer:
    def __init__(self):
        self.bin = bytearray()
        self.j = {
            "asset": {"version": "2.0", "generator": "zvflightsim tools/import_c182.py"},
            "scene": 0,
            "scenes": [{"nodes": [0]}],
            "nodes": [],
            "meshes": [],
            "materials": [],
            "textures": [],
            "images": [],
            "samplers": [],
            "accessors": [],
            "bufferViews": [],
            "buffers": [],
        }

    def view(self, data, target=None):
        while len(self.bin) % 4:
            self.bin.append(0)
        v = {"buffer": 0, "byteOffset": len(self.bin), "byteLength": len(data)}
        if target:
            v["target"] = target
        self.bin += data
        self.j["bufferViews"].append(v)
        return len(self.j["bufferViews"]) - 1

    def accessor(self, arr, kind, target, minmax=False):
        arr = np.ascontiguousarray(arr)
        comp = {np.dtype("<f4"): 5126, np.dtype("<u4"): 5125, np.dtype("<u2"): 5123}[arr.dtype]
        a = {
            "bufferView": self.view(arr.tobytes(), target),
            "componentType": comp,
            "count": len(arr),
            "type": kind,
        }
        if minmax:
            a["min"] = arr.min(0).tolist()
            a["max"] = arr.max(0).tolist()
        self.j["accessors"].append(a)
        return len(self.j["accessors"]) - 1

    def node(self, name, matrix=None, parent=None):
        nd = {"name": name}
        if matrix is not None:
            t = matrix[:3, 3]
            q = matrix_quat(matrix[:3, :3])
            if np.abs(t).max() > 1e-9:
                nd["translation"] = t.tolist()
            if abs(q[3]) < 1 - 1e-9:
                nd["rotation"] = q
        self.j["nodes"].append(nd)
        idx = len(self.j["nodes"]) - 1
        if parent is not None:
            self.j["nodes"][parent].setdefault("children", []).append(idx)
        return idx

    def primitive(self, pos, nrm, uvs, idx, material):
        attrs = {
            "POSITION": self.accessor(pos.astype("<f4"), "VEC3", 34962, True),
            "NORMAL": self.accessor(nrm.astype("<f4"), "VEC3", 34962),
        }
        for k, uv in enumerate(uvs):
            attrs[f"TEXCOORD_{k}"] = self.accessor(uv.astype("<f4"), "VEC2", 34962)
        itype = "<u2" if len(pos) < 65536 else "<u4"
        p = {"attributes": attrs, "indices": self.accessor(idx.astype(itype), "SCALAR", 34963)}
        if material is not None:
            p["material"] = material
        return p

    def save(self, path):
        j = {k: v for k, v in self.j.items() if v != []}
        while len(self.bin) % 4:
            self.bin.append(0)
        j["buffers"] = [{"byteLength": len(self.bin)}]
        js = json.dumps(j, separators=(",", ":")).encode()
        js += b" " * (-len(js) % 4)
        total = 12 + 8 + len(js) + 8 + len(self.bin)
        with open(path, "wb") as f:
            f.write(struct.pack("<III", 0x46546C67, 2, total))
            f.write(struct.pack("<II", len(js), 0x4E4F534A) + js)
            f.write(struct.pack("<II", len(self.bin), 0x004E4942) + bytes(self.bin))


def model_frame():
    flip = np.diag([-1.0, 1.0, -1.0, 1.0])  # nose from -Z to +Z
    scale = np.diag([SCALE, SCALE, SCALE, 1.0])
    move = np.eye(4)
    move[:3, 3] = OFFSET
    return move @ scale @ flip


def convert_images(src, w, used):
    """Copies the used images, smaller; returns source -> output index."""
    out = {}
    for i in sorted(used):
        img = Image.open(io.BytesIO(src.image_bytes(i)))
        img.load()
        alpha = img.mode in ("RGBA", "LA") or (img.mode == "P" and "transparency" in img.info)
        img = img.convert("RGBA" if alpha else "RGB")
        if alpha and img.getchannel("A").getextrema()[0] == 255:
            img, alpha = img.convert("RGB"), False
        if max(img.size) > MAX_TEXTURE:
            f = MAX_TEXTURE / max(img.size)
            img = img.resize((round(img.size[0] * f), round(img.size[1] * f)), Image.LANCZOS)
        buf = io.BytesIO()
        big = img.size[0] * img.size[1] > 256 * 256
        if not alpha and big:
            img.save(buf, "JPEG", quality=JPEG_QUALITY, optimize=True)
            mime = "image/jpeg"
        else:
            img.save(buf, "PNG", optimize=True)
            mime = "image/png"
        w.j["images"].append({"bufferView": w.view(buf.getvalue()), "mimeType": mime})
        out[i] = len(w.j["images"]) - 1
    return out


def copy_materials(src, w):
    textures = {}

    def tex(info):
        t = src.j["textures"][info["index"]]
        textures.setdefault(info["index"], t["source"])
        return info

    mats = []
    for m in src.j["materials"]:
        m = json.loads(json.dumps(m))
        # Specular and clearcoat layers are not used by the sim's renderer.
        m.pop("extensions", None)
        for key in ("normalTexture", "emissiveTexture", "occlusionTexture"):
            if key in m:
                tex(m[key])
        pbr = m.get("pbrMetallicRoughness", {})
        for key in ("baseColorTexture", "metallicRoughnessTexture"):
            if key in pbr:
                tex(pbr[key])
        mats.append(m)
    images = convert_images(src, w, set(textures.values()))
    w.j["samplers"] = src.j.get("samplers", [])
    tex_out = {}
    for ti, img in sorted(textures.items()):
        t = {"source": images[img]}
        if "sampler" in src.j["textures"][ti]:
            t["sampler"] = src.j["textures"][ti]["sampler"]
        w.j["textures"].append(t)
        tex_out[ti] = len(w.j["textures"]) - 1

    def remap(d):
        for k, v in d.items():
            if isinstance(v, dict):
                if "index" in v and k.endswith("Texture"):
                    v["index"] = tex_out[v["index"]]
                else:
                    remap(v)

    for m in mats:
        remap(m)
    w.j["materials"] = mats


def main(src_path, out_path):
    src = Source(src_path)
    w = Writer()
    copy_materials(src, w)
    frame = model_frame()

    skin = src.j["skins"][0]
    joints = skin["joints"]
    ibm = src.accessor(skin["inverseBindMatrices"]).reshape(-1, 4, 4).transpose(0, 2, 1)
    joint_set = set(joints)

    # Bone nodes, parents first, each with its scale stripped.
    root = w.node("C182")
    rest = {}  # source joint -> rigid model-frame transform
    out_node = {}
    order = []

    def visit(i):
        order.append(i)
        for c in src.nodes[i].get("children", []):
            if c in joint_set:
                visit(c)

    top = [jn for jn in joints if src.parent.get(jn) not in joint_set]
    for t in top:
        visit(t)
    for jn in order:
        rest[jn] = rigid(frame @ src.glob(jn))
        p = src.parent.get(jn)
        parent_rest = rest[p] if p in rest else np.eye(4)
        name = strip_suffix(src.nodes[jn].get("name", f"bone{jn}"))
        name = NAMES.get(name, name)
        out_node[jn] = w.node(name, np.linalg.inv(parent_rest) @ rest[jn], out_node.get(p, root))

    def emit(parent, name, groups):
        """groups: list of (positions, normals, uvs, indices, material)."""
        prims = [w.primitive(*g) for g in groups]
        w.j["meshes"].append({"name": name, "primitives": prims})
        n = w.node(name, None, parent)
        w.j["nodes"][n]["mesh"] = len(w.j["meshes"]) - 1

    per_joint = {}
    for i, nd in enumerate(src.nodes):
        if "mesh" not in nd:
            continue
        skinned = nd.get("skin") == 0
        if not skinned and nd.get("skin") is not None:
            continue  # remove-before-flight covers
        name = src.nodes[src.parent[i]].get("name", "")
        if not skinned and ".col" in name:
            continue  # collision shapes
        for pr in src.j["meshes"][nd["mesh"]]["primitives"]:
            a = pr["attributes"]
            pos = src.accessor(a["POSITION"]).astype(float)
            nrm = src.accessor(a["NORMAL"]).astype(float)
            uvs = [src.accessor(a[k]).astype(float) for k in ("TEXCOORD_0", "TEXCOORD_1") if k in a]
            idx = src.accessor(pr["indices"]).reshape(-1) if "indices" in pr else np.arange(len(pos))
            tri = idx.reshape(-1, 3)
            if skinned:
                jw = src.accessor(a["WEIGHTS_0"])
                jj = src.accessor(a["JOINTS_0"]).astype(int)
                bone = jj[np.arange(len(jj)), jw.argmax(1)]
                tri_bone = bone[tri[:, 0]]
            else:
                tri_bone = np.full(len(tri), -1)
            for k in np.unique(tri_bone):
                sel = tri[tri_bone == k]
                used, inv = np.unique(sel.reshape(-1), return_inverse=True)
                if k >= 0:
                    jn = joints[k]
                    m = np.linalg.inv(rest[jn]) @ frame @ src.glob(jn) @ ibm[k]
                else:
                    jn = None
                    m = frame @ src.glob(i)
                p = np.c_[pos[used], np.ones(len(used))] @ m.T
                n = nrm[used] @ m[:3, :3].T
                n /= np.maximum(np.linalg.norm(n, axis=1, keepdims=True), 1e-12)
                group = (p[:, :3], n, [uv[used] for uv in uvs], inv.astype(np.int64), pr.get("material"))
                per_joint.setdefault(jn, []).append(group)

    for jn, groups in per_joint.items():
        parent = out_node[jn] if jn is not None else root
        base = w.j["nodes"][parent]["name"]
        emit(parent, f"{base}Mesh", groups)

    add_prop_disc(w, src, out_node, rest, joints, per_joint)
    w.save(out_path)
    print(f"wrote {out_path}: {len(w.j['nodes'])} nodes, {len(w.j['meshes'])} meshes, {len(w.bin) / 1e6:.1f} MB")


def add_prop_disc(w, src, out_node, rest, joints, per_joint):
    """Translucent disc in the blades' plane, shown when they spin fast."""
    hub = next(jn for jn in joints if w.j["nodes"][out_node[jn]]["name"] == "Propeller")
    blades = next(jn for jn in joints if w.j["nodes"][out_node[jn]]["name"] == "PropBlades")
    # Blade vertices in the hub frame (the hub turns about its +Y axis).
    rel = np.linalg.inv(rest[hub]) @ rest[blades]
    pts = np.concatenate([g[0] for g in per_joint[blades]])
    pts = (np.c_[pts, np.ones(len(pts))] @ rel.T)[:, :3]
    radius = float(np.sqrt(pts[:, 0] ** 2 + pts[:, 2] ** 2).max())
    y = float(np.median(pts[:, 1]))
    seg = 48
    ring = [(radius * math.cos(2 * math.pi * s / seg), y, radius * math.sin(2 * math.pi * s / seg)) for s in range(seg)]
    pos = np.array([(0.0, y, 0.0)] + ring)
    nrm = np.tile([0.0, 1.0, 0.0], (len(pos), 1))
    uv = np.zeros((len(pos), 2))
    idx = np.array([[0, 1 + s, 1 + (s + 1) % seg] for s in range(seg)]).reshape(-1)
    w.j["materials"].append(
        {
            "name": "prop_disc",
            "pbrMetallicRoughness": {"baseColorFactor": [0.1, 0.1, 0.1, 0.12], "metallicFactor": 0.0, "roughnessFactor": 1.0},
            "alphaMode": "BLEND",
            "doubleSided": True,
        }
    )
    prim = w.primitive(pos, nrm, [uv], idx, len(w.j["materials"]) - 1)
    w.j["meshes"].append({"name": "PropDisc", "primitives": [prim]})
    n = w.node("PropDisc", None, out_node[hub])
    w.j["nodes"][n]["mesh"] = len(w.j["meshes"]) - 1


if __name__ == "__main__":
    main(sys.argv[1], sys.argv[2])
