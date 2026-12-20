# App icon source

`icon-1024.png` is the master render. Every other icon file is derived from it:
`assets/icon.ico`, `icon-256.png`, `icon-64.rgba`, `icon.svg` and the installer bitmaps.

`icon3d.js` is the Blender scene, written in Psychoscript for
[Baku](https://anoma.ly) (headless Blender 5.3). It renders the final icon with these parameters:

```sh
ba --session icon script icon3d.js --root . --params '{"variant":"dots","crt":true,"noscan":true,"glass":"raised","smoke":true,"thick":0.28,"bev":0.22,"profile":0.6,"rs":90,"rim":0.35,"tilt":0,"glassOnly":true,"env":1.0,"metal":[0.5,0.51,0.55,1],"mrough":0.13,"refl":"L","samples":160}'
```
