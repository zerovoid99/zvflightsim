#!/usr/bin/env python3
"""Generate a low-poly Cessna 172 stand-in model as glTF binary (.glb).

Pure standard library. The model is a placeholder with correct proportions
and separately hinged control surfaces so the sim's animation path is
exercised; swap in an artist-made model later via aircraft.toml.

Coordinates in this script are (fwd, right, up) metres relative to the JSBSim
CG; they are written in glTF convention (+X left, +Y up, +Z forward).

Usage: python3 tools/gen_c172_glb.py assets/aircraft/c172p/c172p.glb
"""

import json
import math
import struct
import sys


def to_gltf(p):
    fwd, right, up = p
    return (-right, up, fwd)


def sub(a, b):
    return tuple(x - y for x, y in zip(a, b))


def add(a, b):
    return tuple(x + y for x, y in zip(a, b))


def scale(a, k):
    return tuple(x * k for x in a)


def cross(a, b):
    return (a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0])


def dot(a, b):
    return sum(x * y for x, y in zip(a, b))


def norm(a):
    length = math.sqrt(dot(a, a)) or 1.0
    return scale(a, 1.0 / length)


class Mesh:
    """Flat-shaded triangle soup in glTF space."""

    def __init__(self, material):
        self.material = material
        self.pos = []
        self.nrm = []

    def tri(self, a, b, c, outward_hint=None):
        a, b, c = to_gltf(a), to_gltf(b), to_gltf(c)
        n = cross(sub(b, a), sub(c, a))
        if outward_hint is not None:
            centre = scale(add(add(a, b), c), 1.0 / 3.0)
            if dot(n, sub(centre, to_gltf(outward_hint))) < 0:
                b, c = c, b
                n = scale(n, -1)
        n = norm(n)
        for v in (a, b, c):
            self.pos.append(v)
            self.nrm.append(n)

    def quad(self, a, b, c, d, hint=None):
        self.tri(a, b, c, hint)
        self.tri(a, c, d, hint)

    def quad_toward(self, a, b, c, d, viewer):
        """Quad whose front face is seen from `viewer` (for interiors)."""
        centre = centroid([a, b, c, d])
        mirrored = add(centre, sub(centre, viewer))
        self.quad(a, b, c, d, mirrored)

    def smooth(self, max_angle_deg=40.0):
        """Average normals across faces that share a vertex position and
        meet at less than `max_angle_deg`; sharper creases stay hard."""
        limit = math.cos(math.radians(max_angle_deg))
        face = list(self.nrm)
        groups = {}
        for i, p in enumerate(self.pos):
            groups.setdefault(tuple(round(c, 5) for c in p), []).append(i)
        for members in groups.values():
            for i in members:
                acc = (0.0, 0.0, 0.0)
                for j in members:
                    if dot(face[i], face[j]) >= limit:
                        acc = add(acc, face[j])
                self.nrm[i] = norm(acc)
        return self

    def offset(self, origin):
        """Re-express vertices relative to `origin` (a hinge point)."""
        o = to_gltf(origin)
        self.pos = [sub(p, o) for p in self.pos]
        return self


def centroid(points):
    return scale(tuple(map(sum, zip(*points))), 1.0 / len(points))


def loft(mesh, sections, cap=True):
    """Connect equal-length convex polygon sections into a closed solid."""
    inside = centroid([p for s in sections for p in s])
    n = len(sections[0])
    for s0, s1 in zip(sections, sections[1:]):
        for i in range(n):
            j = (i + 1) % n
            mesh.quad(s0[i], s0[j], s1[j], s1[i], inside)
    if cap:
        for s in (sections[0], sections[-1]):
            c = centroid(s)
            for i in range(n):
                mesh.tri(c, s[i], s[(i + 1) % n], inside)
    return mesh


def fuselage_section(fwd, half_w, top, bottom, rounding=0.35, arc=4):
    """Rectangular section with elliptically rounded corners: flat sides,
    roof and belly joined by `arc` segments per corner."""
    h = top - bottom
    cw, ch = half_w * rounding, h * rounding * 0.6
    corners = (
        ((half_w - cw, top - ch), 90.0),     # top right
        ((half_w - cw, bottom + ch), 0.0),   # bottom right
        ((-half_w + cw, bottom + ch), -90.0),  # bottom left
        ((-half_w + cw, top - ch), 180.0),   # top left
    )
    out = []
    for (cy, cz), start in corners:
        for k in range(arc + 1):
            a = math.radians(start - 90.0 * k / arc)
            out.append((fwd, cy + cw * math.cos(a), cz + ch * math.sin(a)))
    return out


def airfoil(le_fwd, chord, right, up, thick, start=0.0, end=1.0):
    """Six-point airfoil slice between chord fractions `start`..`end`."""
    def at(frac, dz):
        return (le_fwd - chord * frac, right, up + dz)
    t = thick
    shape = lambda f: t * 0.5 * (1.0 - abs(f - 0.3) / 0.75) if f < 1.0 else 0.0
    mid = (start + end) / 2.0
    return [
        at(start, 0.0 if start == 0.0 else shape(start) * 0.2),
        at(start + (mid - start) * 0.5, shape(start + (mid - start) * 0.5)),
        at(end - (end - mid) * 0.5, shape(end - (end - mid) * 0.5)),
        at(end, 0.0),
        at(end - (end - mid) * 0.5, -shape(end - (end - mid) * 0.5) * 0.4),
        at(start + (mid - start) * 0.5, -shape(start + (mid - start) * 0.5) * 0.4),
    ]


def box_along(mesh, a, b, w, h):
    """Rectangular strut from a to b."""
    axis = norm(sub(b, a))
    up = (0.0, 0.0, 1.0) if abs(axis[2]) < 0.9 else (1.0, 0.0, 0.0)
    s = norm(cross(axis, up))
    u = norm(cross(s, axis))
    corners = lambda p: [
        add(add(p, scale(s, sx * w / 2)), scale(u, sy * h / 2))
        for sx, sy in ((-1, -1), (1, -1), (1, 1), (-1, 1))
    ]
    return loft(mesh, [corners(a), corners(b)])


def cylinder(mesh, centre, axis, radius, length, n=14):
    axis = norm(axis)
    ref = (0.0, 0.0, 1.0) if abs(axis[2]) < 0.9 else (1.0, 0.0, 0.0)
    s = norm(cross(axis, ref))
    u = cross(axis, s)
    ring = lambda c: [
        add(c, add(scale(s, radius * math.cos(2 * math.pi * k / n)), scale(u, radius * math.sin(2 * math.pi * k / n))))
        for k in range(n)
    ]
    a = add(centre, scale(axis, -length / 2))
    b = add(centre, scale(axis, length / 2))
    return loft(mesh, [ring(a), ring(b)])


# ------------------------------------------------------------------ model --

WHITE, RED, GLASS, DARK, TIRE, CABIN, PANEL, SEAT, KNOB, BLUR = range(10)
MATERIALS = [
    {"name": "Paint", "pbrMetallicRoughness": {"baseColorFactor": [0.92, 0.92, 0.94, 1], "metallicFactor": 0.0, "roughnessFactor": 0.45}},
    {"name": "Trim", "pbrMetallicRoughness": {"baseColorFactor": [0.62, 0.06, 0.07, 1], "metallicFactor": 0.0, "roughnessFactor": 0.45}},
    {"name": "Glass", "pbrMetallicRoughness": {"baseColorFactor": [0.07, 0.09, 0.12, 1], "metallicFactor": 0.2, "roughnessFactor": 0.08}},
    {"name": "Metal", "pbrMetallicRoughness": {"baseColorFactor": [0.18, 0.18, 0.2, 1], "metallicFactor": 0.6, "roughnessFactor": 0.4}},
    {"name": "Rubber", "pbrMetallicRoughness": {"baseColorFactor": [0.04, 0.04, 0.04, 1], "metallicFactor": 0.0, "roughnessFactor": 0.9}},
    {"name": "Cabin", "pbrMetallicRoughness": {"baseColorFactor": [0.36, 0.35, 0.33, 1], "metallicFactor": 0.0, "roughnessFactor": 0.85}},
    {"name": "PanelPaint", "pbrMetallicRoughness": {"baseColorFactor": [0.06, 0.06, 0.065, 1], "metallicFactor": 0.0, "roughnessFactor": 0.7}},
    {"name": "Seat", "pbrMetallicRoughness": {"baseColorFactor": [0.30, 0.22, 0.15, 1], "metallicFactor": 0.0, "roughnessFactor": 0.9}},
    {"name": "Knob", "pbrMetallicRoughness": {"baseColorFactor": [0.03, 0.03, 0.03, 1], "metallicFactor": 0.1, "roughnessFactor": 0.5}},
    {"name": "PropBlur", "alphaMode": "BLEND", "doubleSided": True,
     "pbrMetallicRoughness": {"baseColorFactor": [0.12, 0.12, 0.13, 0.22], "metallicFactor": 0.0, "roughnessFactor": 0.8}},
]

# Pilot eye (left seat), body coords relative to the CG. Must match
# aircraft.toml (JSBSim eyepoint + eye_offset).
EYE = (0.10, -0.27, 0.29)
# Instrument panel face: fwd position at the bottom edge, lean-back angle.
PANEL_FWD = 0.72
PANEL_TOP, PANEL_BOTTOM = 0.08, -0.32
PANEL_TILT = math.radians(12.0)
CABIN_HALF_W = 0.52
FLOOR, ROOF, SILL = -0.45, 0.80, 0.05
FIREWALL, REAR = 0.95, -1.05


def panel_point(right, up):
    """Point on the (leaned back) panel face."""
    return (PANEL_FWD - (up - PANEL_BOTTOM) * math.tan(PANEL_TILT), right, up)


def cockpit(nodes):
    """Cabin interior seen from the pilot's seat."""
    cab = Mesh(CABIN)
    w = CABIN_HALF_W
    # Floor, rear bulkhead and headliner.
    cab.quad_toward((FIREWALL, -w, FLOOR), (FIREWALL, w, FLOOR), (REAR, w, FLOOR), (REAR, -w, FLOOR), EYE)
    cab.quad_toward((REAR, -w, FLOOR), (REAR, w, FLOOR), (REAR, w, ROOF), (REAR, -w, ROOF), EYE)
    cab.quad_toward((0.35, -w, ROOF), (0.35, w, ROOF), (REAR, w, ROOF), (REAR, -w, ROOF), EYE)
    for side in (-1, 1):
        y = side * w
        # Lower door panels and the area under the panel.
        cab.quad_toward((FIREWALL, y, FLOOR), (REAR, y, FLOOR), (REAR, y, SILL), (FIREWALL, y, SILL), EYE)
        cab.quad_toward((FIREWALL, y, SILL), (PANEL_FWD, y, SILL), (PANEL_FWD, y, 0.12), (FIREWALL, y, 0.12), EYE)
        # Window frame: windscreen (A) pillar, door (B) post, rear post,
        # and the roof rail.
        a0, a1 = (FIREWALL - 0.02, y * 0.97, 0.12), (0.35, y * 0.97, ROOF)
        box_along(cab, a0, a1, 0.05, 0.05)
        box_along(cab, (-0.30, y, SILL), (-0.30, y, ROOF), 0.07, 0.05)
        box_along(cab, (-0.95, y, SILL), (-0.95, y, ROOF), 0.07, 0.05)
        box_along(cab, (0.35, y * 0.97, ROOF - 0.03), (REAR, y * 0.97, ROOF - 0.03), 0.06, 0.06)
        box_along(cab, (FIREWALL, y * 0.98, SILL), (REAR, y * 0.98, SILL), 0.05, 0.04)
    # Centre windscreen post and the compass stand.
    box_along(cab, (FIREWALL - 0.02, 0.0, 0.12), (0.35, 0.0, ROOF), 0.025, 0.025)
    nodes.append(("Cabin", cab, None))

    # Instrument panel with a glareshield, finished in black.
    pnl = Mesh(PANEL)
    tl, tr = panel_point(-w, PANEL_TOP), panel_point(w, PANEL_TOP)
    bl, br = panel_point(-w, PANEL_BOTTOM), panel_point(w, PANEL_BOTTOM)
    pnl.quad_toward(bl, br, tr, tl, EYE)
    # Glareshield: from the panel top to the windscreen base, with a lip.
    lip = 0.04
    g0l, g0r = add(tl, (-lip, 0.0, 0.015)), add(tr, (-lip, 0.0, 0.015))
    g1l, g1r = (FIREWALL, -w, 0.12), (FIREWALL, w, 0.12)
    pnl.quad_toward(g0l, g0r, g1r, g1l, EYE)
    pnl.quad_toward(tl, tr, g0r, g0l, EYE)
    # Lower lip of the panel down to the floor (knee area).
    pnl.quad_toward(bl, br, (PANEL_FWD + 0.1, w, FLOOR), (PANEL_FWD + 0.1, -w, FLOOR), EYE)
    nodes.append(("Panel", pnl, None))

    # Radio stack and engine gauges: dark recesses on the right of centre.
    stack = Mesh(KNOB)
    for (r0, r1, u0, u1) in ((0.02, 0.20, -0.25, 0.04), (0.24, 0.48, -0.06, 0.04)):
        a, b = panel_point(r0, u0), panel_point(r1, u0)
        c, d = panel_point(r1, u1), panel_point(r0, u1)
        off = (-0.004, 0.0, 0.0)
        stack.quad_toward(add(a, off), add(b, off), add(c, off), add(d, off), EYE)
    nodes.append(("RadioStack", stack, None))

    # Cowling top seen over the glareshield.
    cowl = Mesh(WHITE)
    cowl.quad_toward((FIREWALL, -0.44, 0.12), (FIREWALL, 0.44, 0.12), (2.15, 0.26, 0.03), (2.15, -0.26, 0.03), EYE)
    for side in (-1, 1):
        cowl.quad_toward((FIREWALL, side * 0.44, 0.12), (2.15, side * 0.26, 0.03), (2.15, side * 0.30, -0.25), (FIREWALL, side * 0.50, -0.20), EYE)
    nodes.append(("CowlTop", cowl, None))

    # Seats.
    seat = Mesh(SEAT)
    for y in (-0.27, 0.27):
        loft(seat, [
            [(0.25, y - 0.22, -0.30), (0.25, y + 0.22, -0.30), (0.25, y + 0.22, -0.20), (0.25, y - 0.22, -0.20)],
            [(-0.25, y - 0.22, -0.30), (-0.25, y + 0.22, -0.30), (-0.25, y + 0.22, -0.18), (-0.25, y - 0.22, -0.18)],
        ])
        loft(seat, [
            [(-0.22, y - 0.22, -0.20), (-0.22, y + 0.22, -0.20), (-0.30, y + 0.22, -0.20), (-0.30, y - 0.22, -0.20)],
            [(-0.36, y - 0.20, 0.42), (-0.36, y + 0.20, 0.42), (-0.44, y + 0.20, 0.42), (-0.44, y - 0.20, 0.42)],
        ])
    nodes.append(("Seats", seat, None))

    # Control yokes: shaft out of the panel, wheel with two horns. The node
    # origin is on the shaft axis so it can both slide (pitch) and turn
    # (roll).
    for y, tag in ((-0.27, "Left"), (0.27, "Right")):
        yoke = Mesh(KNOB)
        hub = (0.46, y, -0.24)
        box_along(yoke, (PANEL_FWD - 0.06, y, -0.24), hub, 0.035, 0.035)
        box_along(yoke, (0.44, y - 0.15, -0.24), (0.44, y + 0.15, -0.24), 0.035, 0.03)
        for side in (-1, 1):
            box_along(yoke, (0.44, y + side * 0.15, -0.255), (0.43, y + side * 0.15, -0.13), 0.035, 0.035)
        nodes.append((f"Yoke{tag}", yoke.offset(hub), hub))

    # Rudder pedals (pilot side) and the throttle knob.
    for y, tag in ((-0.37, "Left"), (-0.17, "Right")):
        pedal = Mesh(KNOB)
        base = (0.78, y, -0.36)
        loft(pedal, [
            [(0.80, y - 0.05, -0.43), (0.80, y + 0.05, -0.43), (0.80, y + 0.05, -0.30), (0.80, y - 0.05, -0.30)],
            [(0.77, y - 0.05, -0.43), (0.77, y + 0.05, -0.43), (0.74, y + 0.05, -0.30), (0.74, y - 0.05, -0.30)],
        ])
        nodes.append((f"Pedal{tag}", pedal.offset(base), base))
    throttle = Mesh(KNOB)
    knob = (PANEL_FWD - 0.10, 0.0, -0.22)
    box_along(throttle, (PANEL_FWD + 0.02, 0.0, -0.22), knob, 0.012, 0.012)
    cylinder(throttle, knob, (1.0, 0.0, 0.0), 0.022, 0.03)
    nodes.append(("Throttle", throttle.offset(knob), knob))

GROUND = -1.32           # main gear contact, below CG
WING_UP = 1.08           # wing root lower surface height
HALF_SPAN = 5.5
DIHEDRAL = math.radians(1.7)


def wing_le(r):
    """Leading-edge fwd position and chord at spanwise station r (m)."""
    if r <= 2.6:
        return 0.55, 1.63
    t = (r - 2.6) / (HALF_SPAN - 2.6)
    return 0.55 - 0.15 * t, 1.63 - 0.5 * t


def wing_up(r):
    return WING_UP + r * math.tan(DIHEDRAL)


def wing_slices(side, r0, r1, start, end, steps=2):
    out = []
    for k in range(steps + 1):
        r = r0 + (r1 - r0) * k / steps
        le, chord = wing_le(r)
        thick = 0.2 - 0.08 * (r / HALF_SPAN)
        out.append(airfoil(le, chord, side * r, wing_up(r), thick, start, end))
    return out


def hinge_point(side, r0, r1, frac):
    r = (r0 + r1) / 2
    le, chord = wing_le(r)
    return (le - chord * frac, side * r, wing_up(r))


def build():
    nodes = []  # (name, mesh, translation in body coords or None)

    # Fuselage.
    fus = Mesh(WHITE)
    loft(fus, [
        fuselage_section(2.22, 0.30, 0.38, -0.10),
        fuselage_section(1.95, 0.42, 0.50, -0.30),
        fuselage_section(1.25, 0.52, 0.58, -0.45),
        fuselage_section(1.00, 0.55, 0.60, -0.50),
        fuselage_section(0.20, 0.55, 1.08, -0.50),
        fuselage_section(-0.90, 0.53, 1.08, -0.46),
        fuselage_section(-1.90, 0.40, 0.80, -0.26),
        fuselage_section(-4.20, 0.20, 0.62, 0.12),
        fuselage_section(-5.75, 0.10, 0.58, 0.32),
    ])
    nodes.append(("Fuselage", fus.smooth(), None))

    # Windows: windscreen and side windows as thin dark panels.
    glass = Mesh(GLASS)
    hint = (0.0, 0.0, 0.0)
    glass.quad((1.01, -0.50, 0.62), (1.01, 0.50, 0.62), (0.22, 0.50, 1.10), (0.22, -0.50, 1.10), hint)
    for side in (-1, 1):
        y = side * 0.565
        glass.quad((0.85, y, 0.62), (-0.85, y, 0.62), (-0.85, y, 1.0), (0.2, y, 1.0), hint)
        glass.quad((-1.0, side * 0.52, 0.55), (-1.85, side * 0.41, 0.48), (-1.85, side * 0.41, 0.74), (-1.0, side * 0.52, 1.0), hint)
    nodes.append(("Windows", glass, None))

    # Wings: fixed structure ahead of 72 % chord, plus tip fill behind it.
    wing = Mesh(WHITE)
    for side in (-1, 1):
        loft(wing, wing_slices(side, 0.5, HALF_SPAN, 0.0, 0.72, steps=6))
        loft(wing, wing_slices(side, 0.5, 0.62, 0.72, 1.0, steps=1))
        loft(wing, wing_slices(side, 5.25, HALF_SPAN, 0.72, 1.0, steps=1))
        # Struts from the lower fuselage to the wing.
        box_along(wing, (0.15, side * 0.50, -0.40), (0.0, side * 2.65, wing_up(2.65) - 0.02), 0.09, 0.035)
    nodes.append(("Wing", wing.smooth(50.0), None))

    # Hinged surfaces (vertices relative to hinge line).
    for side, tag in ((-1, "Left"), (1, "Right")):
        flap = loft(Mesh(WHITE), wing_slices(side, 0.62, 3.0, 0.72, 1.0, steps=1))
        hp = hinge_point(side, 0.62, 3.0, 0.72)
        nodes.append((f"Flap{tag}", flap.smooth(50.0).offset(hp), hp))
        ail = loft(Mesh(WHITE), wing_slices(side, 3.0, 5.25, 0.72, 1.0, steps=1))
        hp = hinge_point(side, 3.0, 5.25, 0.72)
        nodes.append((f"Aileron{tag}", ail.smooth(50.0).offset(hp), hp))

    # Horizontal tail: stabiliser + elevator (hinge at fwd -5.32).
    stab = Mesh(WHITE)
    elev = Mesh(WHITE)
    for side in (-1, 1):
        s_secs = [airfoil(-4.72, 0.60, side * r, 0.42, 0.08) for r in (0.0, 1.7)]
        loft(stab, s_secs)
        e_secs = [airfoil(-5.32, 0.45 - 0.08 * (r / 1.7), side * r, 0.42, 0.05) for r in (0.08, 1.7)]
        loft(elev, e_secs)
    elev_hinge = (-5.32, 0.0, 0.42)
    nodes.append(("Stabilizer", stab.smooth(50.0), None))
    nodes.append(("Elevator", elev.smooth(50.0).offset(elev_hinge), elev_hinge))

    # Vertical tail: fin + rudder (hinge at fwd -5.42).
    fin = Mesh(WHITE)
    loft(fin, [
        [(-4.40, -0.05, 0.60), (-4.40, 0.05, 0.60), (-5.42, 0.05, 0.60), (-5.42, -0.05, 0.60)],
        [(-5.15, -0.03, 1.85), (-5.15, 0.03, 1.85), (-5.42, 0.03, 1.85), (-5.42, -0.03, 1.85)],
    ])
    nodes.append(("Fin", fin, None))
    rud = Mesh(RED)
    loft(rud, [
        [(-5.42, -0.04, 0.45), (-5.42, 0.04, 0.45), (-5.95, 0.0, 0.45), (-5.95, 0.0, 0.45)],
        [(-5.42, -0.03, 1.95), (-5.42, 0.03, 1.95), (-5.80, 0.0, 1.95), (-5.80, 0.0, 1.95)],
    ])
    rud_hinge = (-5.42, 0.0, 1.0)
    nodes.append(("Rudder", rud.offset(rud_hinge), rud_hinge))

    # Propeller and spinner (spin about the fwd axis).
    hub = (2.30, 0.0, 0.14)
    prop = Mesh(DARK)
    for side in (-1, 1):
        box_along(prop, hub, add(hub, (0.0, 0.0, side * 0.95)), 0.11, 0.025)
    nodes.append(("Propeller", prop.offset(hub), hub))
    # Spinning-propeller disc, shown instead of the blades at speed.
    disc = Mesh(BLUR)
    n = 32
    for k in range(n):
        a0, a1 = 2 * math.pi * k / n, 2 * math.pi * (k + 1) / n
        p0 = (hub[0] - 0.02, 0.95 * math.cos(a0), hub[2] + 0.95 * math.sin(a0))
        p1 = (hub[0] - 0.02, 0.95 * math.cos(a1), hub[2] + 0.95 * math.sin(a1))
        disc.tri((hub[0] - 0.02, 0.0, hub[2]), p0, p1, (hub[0] - 1.0, 0.0, hub[2]))
    nodes.append(("PropDisc", disc.offset(hub), hub))
    spinner = Mesh(RED)
    ring = lambda f, r: [(f, r * math.cos(2 * math.pi * k / 20), 0.14 + r * math.sin(2 * math.pi * k / 20)) for k in range(20)]
    loft(spinner, [ring(2.20, 0.17), ring(2.30, 0.16), ring(2.38, 0.13), ring(2.45, 0.08), ring(2.50, 0.02)])
    nodes.append(("Spinner", spinner.smooth(50.0), None))

    # Landing gear.
    gear = Mesh(DARK)
    tires = Mesh(TIRE)
    for side in (-1, 1):
        axle = (-0.44, side * 1.09, GROUND + 0.20)
        box_along(gear, (-0.40, side * 0.40, -0.42), axle, 0.10, 0.03)
        cylinder(tires, axle, (0.0, 1.0, 0.0), 0.20, 0.13)
    nose_axle = (1.21, 0.0, -1.42 + 0.17)
    box_along(gear, (1.25, 0.0, -0.20), nose_axle, 0.06, 0.06)
    cylinder(tires, nose_axle, (0.0, 1.0, 0.0), 0.17, 0.11)
    nodes.append(("Gear", gear, None))
    nodes.append(("Tires", tires.smooth(40.0), None))

    # Wheel fairings ("speed pants"), open at the bottom of each tyre.
    pants = Mesh(WHITE)
    for axle, k in (((-0.44, -1.09, GROUND + 0.20), 1.0), ((-0.44, 1.09, GROUND + 0.20), 1.0),
                    ((1.21, 0.0, -1.42 + 0.17), 0.85)):
        f, y, c = axle
        profile = ((0.50, 0.03, 0.03, -0.05), (0.35, 0.10, 0.17, -0.15), (0.10, 0.12, 0.24, -0.17),
                   (-0.15, 0.12, 0.24, -0.17), (-0.45, 0.07, 0.16, -0.08), (-0.62, 0.02, 0.05, 0.0))
        loft(pants, [
            [(p[0], p[1] + y, p[2]) for p in fuselage_section(f + df * k, hw * k, c + top * k, c + bot * k, 0.8, 3)]
            for df, hw, top, bot in profile
        ])
    nodes.append(("WheelPants", pants.smooth(50.0), None))

    # Trim stripe along the fuselage side.
    stripe = Mesh(RED)
    for side in (-1, 1):
        # Cheat line from the cowling back past the cabin, then a thinner
        # accent line toward the tail. Stations follow the fuselage sides.
        for stations, band0, band1 in (
            (((1.95, 0.42), (1.25, 0.52), (1.00, 0.55), (0.20, 0.55), (-0.90, 0.53), (-1.90, 0.40)), (-0.12, 0.04), (0.08, 0.24)),
            (((-1.90, 0.40), (-4.20, 0.20)), (0.08, 0.15), (0.30, 0.36)),
        ):
            f0, f1 = stations[0][0], stations[-1][0]
            band = lambda f: tuple(lo + (hi - lo) * (f - f0) / (f1 - f0) for lo, hi in zip(band0, band1))
            for (fa, wa), (fb, wb) in zip(stations, stations[1:]):
                (za0, za1), (zb0, zb1) = band(fa), band(fb)
                ya, yb = side * (wa + 0.006), side * (wb + 0.006)
                stripe.quad((fa, ya, za0), (fb, yb, zb0), (fb, yb, zb1), (fa, ya, za1), (fa, 0.0, za0))
    nodes.append(("Stripe", stripe, None))
    cockpit(nodes)
    return nodes


def write_glb(path, nodes):
    bin_data = bytearray()
    buffer_views, accessors, meshes, gltf_nodes = [], [], [], []

    def push(data, target):
        while len(bin_data) % 4:
            bin_data.append(0)
        offset = len(bin_data)
        bin_data.extend(data)
        buffer_views.append({"buffer": 0, "byteOffset": offset, "byteLength": len(data), "target": target})
        return len(buffer_views) - 1

    for name, mesh, hinge in nodes:
        pos = b"".join(struct.pack("<3f", *p) for p in mesh.pos)
        nrm = b"".join(struct.pack("<3f", *n) for n in mesh.nrm)
        lo = [min(p[i] for p in mesh.pos) for i in range(3)]
        hi = [max(p[i] for p in mesh.pos) for i in range(3)]
        accessors.append({"bufferView": push(pos, 34962), "componentType": 5126, "count": len(mesh.pos), "type": "VEC3", "min": lo, "max": hi})
        pa = len(accessors) - 1
        accessors.append({"bufferView": push(nrm, 34962), "componentType": 5126, "count": len(mesh.nrm), "type": "VEC3"})
        na = len(accessors) - 1
        meshes.append({"name": name, "primitives": [{"attributes": {"POSITION": pa, "NORMAL": na}, "material": mesh.material}]})
        node = {"name": name, "mesh": len(meshes) - 1}
        if hinge is not None:
            node["translation"] = list(to_gltf(hinge))
        gltf_nodes.append(node)

    root = {"name": "C172", "children": list(range(len(gltf_nodes)))}
    gltf_nodes.append(root)
    doc = {
        "asset": {"version": "2.0", "generator": "zvflightsim tools/gen_c172_glb.py"},
        "scene": 0,
        "scenes": [{"name": "C172", "nodes": [len(gltf_nodes) - 1]}],
        "nodes": gltf_nodes,
        "meshes": meshes,
        "materials": MATERIALS,
        "accessors": accessors,
        "bufferViews": buffer_views,
        "buffers": [{"byteLength": len(bin_data)}],
    }
    js = json.dumps(doc, separators=(",", ":")).encode()
    js += b" " * (-len(js) % 4)
    bin_data += b"\0" * (-len(bin_data) % 4)
    total = 12 + 8 + len(js) + 8 + len(bin_data)
    with open(path, "wb") as f:
        f.write(struct.pack("<III", 0x46546C67, 2, total))
        f.write(struct.pack("<II", len(js), 0x4E4F534A) + js)
        f.write(struct.pack("<II", len(bin_data), 0x004E4942) + bin_data)


if __name__ == "__main__":
    out = sys.argv[1] if len(sys.argv) > 1 else "assets/aircraft/c172p/c172p.glb"
    model = build()
    write_glb(out, model)
    tris = sum(len(m.pos) // 3 for _, m, _ in model)
    print(f"wrote {out}: {len(model)} nodes, {tris} triangles")
