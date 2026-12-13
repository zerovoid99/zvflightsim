# Cessna 182 Skylane model

`c182.glb` is adapted from **"Cessna 182 Skylane"** by
[VTX](https://sketchfab.com/VTX_car), published on Sketchfab at
<https://sketchfab.com/3d-models/cessna-182-skylane-2dde31b1aa8f484f96bb7ee9d9c5ad26>
under the
[Creative Commons Attribution-NonCommercial-ShareAlike 4.0](https://creativecommons.org/licenses/by-nc-sa/4.0/)
licence (CC BY-NC-SA 4.0).

Changes, made by `tools/import_c182.py`:

- the skinned rig turned into plain nodes, one per moving part;
- moved, turned and scaled (to an 11.0 m span) so its origin is the flight
  model's centre of gravity and its wheels sit on the gear contact points;
- collision meshes and remove-before-flight covers removed, a propeller blur
  disc added;
- textures reduced to at most 2048 px, opaque ones stored as JPEG;
- specular and clearcoat material layers dropped.

This adapted model is likewise licensed under CC BY-NC-SA 4.0. That licence
covers these model files only, not the rest of ZV Flight Sim. It does not
allow commercial use: a commercial build of the sim must leave this aircraft
out (the sim then falls back to the C172).
