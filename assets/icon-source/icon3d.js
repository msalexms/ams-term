// The icon IS the screen: graphite squircle slab, recessed black glass, one big glowing glyph.
// params: variant (prompt|cursor|ams), out, samples, tilt
await ba.session.reset({ width: 1024, height: 1024 });
const S = C.scene;
const set = (b, k, v) => { b.inputs.get(k).default_value = v; };
function mat(name, f) { const m = D.materials.new(name); m.use_nodes = true; f(m.node_tree.nodes.get('Principled BSDF')); return m; }
const mMetal = mat('Graphite', b => { set(b, 'Base Color', params.metal || [0.36, 0.37, 0.40, 1]); set(b, 'Metallic', 1); set(b, 'Roughness', params.mrough ?? 0.1); set(b, 'Coat Weight', 0.6); set(b, 'Coat Roughness', 0.02); });
const mGlass = mat('Glass', b => { set(b, 'Base Color', [0.004, 0.0045, 0.005, 1]); set(b, 'Roughness', 0.04); set(b, 'Coat Weight', 1); set(b, 'Coat Roughness', 0); set(b, 'Specular IOR Level', 0.4); });
const mWall = mat('Wall', b => { set(b, 'Base Color', [0.05, 0.052, 0.058, 1]); set(b, 'Metallic', 1); set(b, 'Roughness', 0.22); });
const emis = (n, c, s) => mat(n, b => { set(b, 'Base Color', [0, 0, 0, 1]); set(b, 'Emission Color', [...c, 1]); set(b, 'Emission Strength', s); });
const GLOW = [0.93, 0.95, 1.0];
const mGlow = emis('Glow', GLOW, params.glow || 3.6), mDim = emis('Dim', [0.6, 0.62, 0.66], 2.0);

// superellipse outline (iOS-like squircle)
function squircle(hw, n, segs) {
  const pts = [];
  for (let i = 0; i < segs; i++) {
    const a = i / segs * Math.PI * 2, c = Math.cos(a), s = Math.sin(a);
    pts.push([hw * Math.sign(c) * Math.pow(Math.abs(c), 2 / n), hw * Math.sign(s) * Math.pow(Math.abs(s), 2 / n)]);
  }
  return pts;
}
// prism along Y from y0 (front) to y1 (back), outline in XZ
async function prism(name, outline, y0, y1, m, bevel) {
  const n = outline.length, pos = [], fv = [], fs = [];
  for (const [x, z] of outline) pos.push(x, y0, z);
  for (const [x, z] of outline) pos.push(x, y1, z);
  const front = []; for (let i = n - 1; i >= 0; i--) front.push(i); fv.push(...front); fs.push(n);
  const back = []; for (let i = 0; i < n; i++) back.push(n + i); fv.push(...back); fs.push(n);
  for (let i = 0; i < n; i++) { const j = (i + 1) % n; fv.push(i, j, n + j, n + i); fs.push(4); }
  const me = D.meshes.new(name); const ob = D.objects.new(name, me); S.collection.objects.link(ob);
  await bulk.mesh_upload({ object: name, positions: new Float32Array(pos), face_vertices: new Int32Array(fv), face_sizes: new Int32Array(fs) });
  C.view_layer.objects.active = ob; ob.select_set(true);
  bpy.ops.object.mode_set({ mode: 'EDIT' }); bpy.ops.mesh.select_all({ action: 'SELECT' }); bpy.ops.mesh.normals_make_consistent({ inside: false }); bpy.ops.object.mode_set({ mode: 'OBJECT' });
  ob.select_set(false);
  if (bevel) { const bv = ob.modifiers.new('Bevel', 'BEVEL'); bv.width = bevel; bv.segments = 8; bv.limit_method = 'ANGLE'; bv.angle_limit = 0.6; bv.harden_normals = false; }
  ob.data.shade_smooth(); ob.data.materials.append(m);
  return ob;
}
const parts = [];
// slab: front at y=0, depth 0.22
const IN = 0.80;
const CRT = !!params.crt;
let slab;
if (!CRT) {
  slab = await prism('Slab', squircle(1.0, 5, 256), -0.11, 0.11, mMetal, 0.07); parts.push(slab);
  parts.push(await prism('Gap', squircle(IN + 0.018, 5, 256), -0.113, -0.09, mWall, 0.006));
  parts.push(await prism('Glass', squircle(IN, 5, 256), -0.122, -0.1, mGlass, 0.008));
} else {
  // metal frame with a real opening
  const O = squircle(1.0, 5, 256), I = squircle(IN + 0.03, 5, 256), n = O.length, y0 = -0.11, y1 = 0.11;
  const pos = [], fv = [], fs = [];
  for (const [x, z] of O) pos.push(x, y0, z);       // 0..n-1 outer front
  for (const [x, z] of I) pos.push(x, y0, z);       // n..2n-1 inner front
  for (const [x, z] of O) pos.push(x, y1, z);       // 2n.. outer back
  for (const [x, z] of I) pos.push(x, y1, z);       // 3n.. inner back
  for (let i = 0; i < n; i++) {
    const j = (i + 1) % n;
    fv.push(i, n + i, n + j, j); fs.push(4);                       // front ring
    fv.push(2 * n + i, 2 * n + j, 3 * n + j, 3 * n + i); fs.push(4); // back ring
    fv.push(i, j, 2 * n + j, 2 * n + i); fs.push(4);                 // outer wall
    fv.push(n + i, 3 * n + i, 3 * n + j, n + j); fs.push(4);         // inner wall
  }
  const me = D.meshes.new('Slab'); slab = D.objects.new('Slab', me); S.collection.objects.link(slab);
  await bulk.mesh_upload({ object: 'Slab', positions: new Float32Array(pos), face_vertices: new Int32Array(fv), face_sizes: new Int32Array(fs) });
  C.view_layer.objects.active = slab; slab.select_set(true);
  bpy.ops.object.mode_set({ mode: 'EDIT' }); bpy.ops.mesh.select_all({ action: 'SELECT' }); bpy.ops.mesh.normals_make_consistent({ inside: false }); bpy.ops.object.mode_set({ mode: 'OBJECT' });
  slab.select_set(false);
  const bv = slab.modifiers.new('Bevel', 'BEVEL'); bv.width = 0.05; bv.segments = 8; bv.limit_method = 'ANGLE'; bv.angle_limit = 0.6;
  slab.data.shade_smooth(); slab.data.materials.append(mMetal); parts.push(slab);
  // dark inner tube wall
  // phosphor screen deep inside, with scanlines
  const mPh = D.materials.new('Phosphor'); mPh.use_nodes = true;
  { const nt = mPh.node_tree, bs = nt.nodes.get('Principled BSDF');
    set(bs, 'Base Color', [0.0, 0.0, 0.0, 1]); set(bs, 'Roughness', 0.6); set(bs, 'Specular IOR Level', 0.1);
    const tc = nt.nodes.new('ShaderNodeTexCoord'), wv = nt.nodes.new('ShaderNodeTexWave'), cr = nt.nodes.new('ShaderNodeValToRGB');
    wv.wave_type = 'BANDS'; wv.bands_direction = 'Z'; wv.inputs.get('Scale').default_value = params.lines || 26; if (params.glass === 'retro') { wv.inputs.get('Scale').default_value = 18; }
    nt.links.new(tc.outputs.get('Object'), wv.inputs.get('Vector'));
    nt.links.new(wv.outputs.get('Fac'), cr.inputs.get('Fac'));
    cr.color_ramp.elements[0].color = [0.0, 0.0, 0.0, 1]; cr.color_ramp.elements[1].color = params.noscan ? [0, 0, 0, 1] : params.glass === 'retro' ? [0.05, 0.052, 0.058, 1] : [0.009, 0.0095, 0.011, 1];
    cr.color_ramp.elements[0].position = 0.35; cr.color_ramp.elements[1].position = 0.65;
    nt.links.new(cr.outputs.get('Color'), bs.inputs.get('Emission Color'));
    set(bs, 'Emission Strength', 1.0); }
  parts.push(await prism('Phosphor', squircle(IN + 0.03, 5, 256), 0.05, 0.08, mPh, 0));
  // thick domed glass in front
  const gs = params.glass || 'clear';
  const tint = (gs === 'smoke' || params.smoke) ? [0.42, 0.43, 0.45, 1] : [0.94, 0.95, 0.97, 1];
  const mDome = mat('Dome', b => { set(b, 'Base Color', tint); set(b, 'Transmission Weight', 1); set(b, 'Roughness', 0.0); set(b, 'IOR', 1.5); });
  if (gs === 'dome') {
    // convex CRT lens: flattened sphere, its rim hidden inside the frame
    bpy.ops.mesh.primitive_uv_sphere_add({ radius: 1, segments: 96, ring_count: 48, location: [0, 0.03, 0] });
    const d = C.active_object; d.name = 'Dome'; d.scale = [0.9, 0.12, 0.9]; d.data.shade_smooth(); d.data.materials.append(mDome); parts.push(d);
  } else if (gs === 'raised') {
    // watch-crystal: thick glass standing proud of the bezel, heavily rounded rim
    const th = params.thick || 0.1, bev = params.bev || 0.06;
    const d = await prism('Dome', squircle(IN + (params.over ?? 0.06), 5, 256), -0.09 - th, -0.06, mDome, 0); parts.push(d);
    const bv = d.modifiers.new('Rim', 'BEVEL'); bv.width = bev; bv.segments = 12; bv.limit_method = 'ANGLE'; bv.angle_limit = 0.6; bv.profile = params.profile ?? 0.5;
  } else if (gs === 'thick') {
    const d = await prism('Dome', squircle(IN + 0.025, 5, 256), -0.135, -0.065, mDome, 0); parts.push(d);
    const bv = d.modifiers.new('Ch', 'BEVEL'); bv.width = 0.022; bv.segments = 2; bv.limit_method = 'ANGLE'; bv.angle_limit = 0.6;
  } else {
    const d = await prism('Dome', squircle(IN + 0.025, 5, 256), -0.125, -0.085, mDome, 0.03); parts.push(d);
  }
  if (gs === 'edgelit') {
    // light leaking along the glass rim
    const ring = squircle(IN + 0.012, 5, 256);
    const cu = D.curves.new('Rim', 'CURVE'); cu.dimensions = '3D'; cu.bevel_depth = 0.006; cu.bevel_resolution = 4;
    const sp = cu.splines.new('POLY'); sp.points.add(ring.length - 1); sp.use_cyclic_u = true;
    ring.forEach(([x, z], i) => { sp.points[i].co = [x, -0.105, z, 1]; });
    const ro = D.objects.new('Rim', cu); S.collection.objects.link(ro); ro.data.materials.append(emis('RimGlow', GLOW, 3)); parts.push(ro);
  }
  if (gs === 'sheen') {
    // classic glossy sheen: transparent-to-white gradient over the top of the glass
    const sm = D.materials.new('Sheen'); sm.use_nodes = true; sm.blend_method = 'BLEND';
    const nt = sm.node_tree; nt.nodes.clear();
    const outN = nt.nodes.new('ShaderNodeOutputMaterial'), mix = nt.nodes.new('ShaderNodeMixShader'), tr = nt.nodes.new('ShaderNodeBsdfTransparent'), em = nt.nodes.new('ShaderNodeEmission');
    const tc = nt.nodes.new('ShaderNodeTexCoord'), sx = nt.nodes.new('ShaderNodeSeparateXYZ'), cr = nt.nodes.new('ShaderNodeValToRGB');
    em.inputs.get('Color').default_value = [1, 1, 1, 1]; em.inputs.get('Strength').default_value = 1;
    nt.links.new(tc.outputs.get('Generated'), sx.inputs.get('Vector'));
    nt.links.new(sx.outputs.get('Z'), cr.inputs.get('Fac'));
    cr.color_ramp.elements[0].position = 0.45; cr.color_ramp.elements[0].color = [0, 0, 0, 1];
    cr.color_ramp.elements[1].position = 1.0; cr.color_ramp.elements[1].color = [0.16, 0.16, 0.16, 1];
    nt.links.new(cr.outputs.get('Color'), mix.inputs[0]);
    nt.links.new(tr.outputs[0], mix.inputs[1]); nt.links.new(em.outputs[0], mix.inputs[2]);
    nt.links.new(mix.outputs[0], outN.inputs.get('Surface'));
    const sh = await prism('Sheen', squircle(IN + 0.01, 5, 256), -0.128, -0.127, sm, 0); parts.push(sh);
  }

}
// content on glass (front-facing -Y)
const font = D.fonts.load('C:/Windows/Fonts/consolab.ttf');
function text(name, body, size, loc, m, align) {
  const cu = D.curves.new(name, 'FONT'); cu.body = body; cu.font = font; cu.size = size; cu.extrude = 0.006;
  cu.align_x = align || 'LEFT'; cu.align_y = 'CENTER';
  const o = D.objects.new(name, cu); S.collection.objects.link(o); o.location = loc; o.rotation_euler = [Math.PI / 2, 0, 0];
  o.data.materials.append(m); parts.push(o); return o;
}
function block(name, hx, hz, loc, m) {
  bpy.ops.mesh.primitive_cube_add({ size: 2, location: loc }); const o = C.active_object; o.name = name; o.scale = [hx, 0.006, hz];
  bpy.ops.object.transform_apply({ location: false, rotation: false, scale: true });
  const bv = o.modifiers.new('B', 'BEVEL'); bv.width = Math.min(hx, hz) * 0.25; bv.segments = 4; bv.limit_method = 'NONE';
  o.data.materials.append(m); parts.push(o); return o;
}
const yc = params.crt ? 0.045 : -0.127;
function tube(name, pts, r, m) {
  const y = yc - 0.01;
  for (let i = 0; i < pts.length - 1; i++) {
    const [x0, z0] = pts[i], [x1, z1] = pts[i + 1], dx = x1 - x0, dz = z1 - z0, len = Math.hypot(dx, dz);
    bpy.ops.mesh.primitive_cylinder_add({ radius: r, depth: len, vertices: 32, location: [(x0 + x1) / 2, y, (z0 + z1) / 2], rotation: [0, Math.atan2(dx, dz), 0] });
    const c = C.active_object; c.name = name + i; c.scale = [1, 0.3, 1]; c.data.shade_smooth(); c.data.materials.append(m); parts.push(c);
  }
  for (const [x, z] of pts) {
    bpy.ops.mesh.primitive_uv_sphere_add({ radius: r, segments: 32, ring_count: 16, location: [x, y, z] });
    const c = C.active_object; c.scale = [1, 0.3, 1]; c.data.shade_smooth(); c.data.materials.append(m); parts.push(c);
  }
}
const V = {
  prompt() {           // big ">_"
    text('Chev', '>', 1.0, [-0.52, yc, 0.08], mGlow); D.curves.get('Chev').offset = 0.012;
    block('Under', 0.2, 0.055, [0.33, yc, -0.2], mGlow);
  },
  cursor() {           // one huge block cursor, a dim prompt beside it
    text('Dollar', '$', 0.62, [-0.52, yc, 0.0], mDim);
    block('Cursor', 0.15, 0.27, [0.12, yc, 0.0], mGlow);
  },
  // rounded thick chevron + underscore built as tubes with round caps
  rounded() {
    tube('Chev', [[-0.42, 0.3], [-0.08, 0.06], [-0.42, -0.18]], 0.075, mGlow);
    tube('Under', [[0.12, -0.2], [0.5, -0.2]], 0.07, mGlow);
  },
  // thin neon-tube look
  neon() {
    tube('Chev', [[-0.4, 0.3], [-0.06, 0.06], [-0.4, -0.18]], 0.032, emis('Neon', GLOW, 7));
    tube('Under', [[0.14, -0.2], [0.5, -0.2]], 0.032, D.materials.get('Neon'));
  },
  // chevron + solid block cursor
  block() {
    text('Chev', '>', 1.0, [-0.55, yc, 0.08], mGlow); D.curves.get('Chev').offset = 0.012;
    block('Cur', 0.13, 0.22, [0.33, yc, 0.02], mGlow);
  },
  // LED dot-matrix ">_"
  dots() {
    const G = [
      '1000000000',
      '0100000000',
      '0010000000',
      '0001000000',
      '0010000000',
      '0100000000',
      '1000011111'];
    const off = emis('Off', [0.5, 0.52, 0.56], params.crt ? 0.05 : 0.12); const ledOn = emis('LedOn', GLOW, 6);
    const p = 0.112, cols = 10, rows = 7;
    for (let r = 0; r < rows; r++) for (let c = 0; c < cols; c++) {
      const on = G[r][c] === '1';
      bpy.ops.mesh.primitive_uv_sphere_add({ radius: on ? 0.044 : 0.03, segments: 16, ring_count: 8, location: [-0.504 + c * p, yc, 0.336 - r * p] });
      const o = C.active_object; o.scale = [1, 0.35, 1]; o.data.shade_smooth(); o.data.materials.append(on ? (params.crt ? ledOn : mGlow) : off); parts.push(o);
    }
  },
  // history: dim previous lines, bright live prompt
  history() {
    const small = 0.2;
    text('H1', '> ls', small, [-0.58, yc, 0.42], mDim);
    text('H2', '> ssh ams', small, [-0.58, yc, 0.24], mDim);
    text('Chev', '>', 0.62, [-0.6, yc, -0.12], mGlow);
    block('Under', 0.13, 0.04, [0.02, yc, -0.32], mGlow);
  },
  ams() {              // brand + cursor
    text('Ams', 'ams', 0.6, [-0.5, yc, 0.02], mGlow);
    block('Cursor', 0.085, 0.16, [0.5, yc, 0.02], mGlow);
  },
};
V[params.variant]();

// tilt the whole icon slightly so the beveled edges read as 3D
const root = D.objects.new('Root', null); S.collection.objects.link(root);
for (const p of parts) p.parent = root;
const tilt = params.tilt ?? 1;
root.rotation_euler = [0.16 * tilt, 0, -0.2 * tilt];

// studio: big softboxes that only show up in reflections
function area(name, loc, sx, sy, power, cam) {
  const ld = D.lights.new(name, 'AREA'); ld.shape = 'RECTANGLE'; ld.size = sx; ld.size_y = sy; ld.energy = power;
  const o = D.objects.new(name, ld); S.collection.objects.link(o); o.location = loc; o.visible_camera = !!cam;
  o.rotation_euler = Vector([0, 0, 0]).sub(Vector(loc)).to_track_quat('-Z', 'Y').to_euler();
}
area('TopBox', [0, -3.5, 5.0], 14, 2.2, 900);
area('LeftStrip', [-4.0, -2.5, 0.5], 0.6, 5, 520); area('Under', [0, -3.0, -4.0], 10, 1.2, 260); D.objects.get('Under').visible_glossy = false; area('Kick', [3.0, -4.0, 3.0], 0.4, 3, 300);
area('RightStrip', [4.0, -1.5, 0.8], 0.5, 5, 220);
area('Front', [0, -6, 0.6], 4, 4, 60); D.objects.get('Front').visible_glossy = false;
// reflection-only emitters (seen only in glossy bounces)
async function reflector(kind) {
  const em = D.materials.new('Refl'); em.use_nodes = true; const nt = em.node_tree; nt.nodes.clear();
  const e = nt.nodes.new('ShaderNodeEmission'), o = nt.nodes.new('ShaderNodeOutputMaterial');
  e.inputs.get('Strength').default_value = params.rs || 6; nt.links.new(e.outputs[0], o.inputs.get('Surface'));
  const objs = [];
  const quad = (name, cx, cz, w, h, rot) => {
    bpy.ops.mesh.primitive_plane_add({ size: 1, location: [cx, -6, cz], rotation: [Math.PI / 2, rot || 0, 0] });
    const q = C.active_object; q.name = name; q.scale = [w, h, 1]; q.data.materials.append(em); objs.push(q);
  };
  if (kind === 'top') quad('R', 0, 3.2, 7, 1.6);
  if (kind === 'diag') quad('R', -0.6, 1.6, 0.9, 9, -0.6);
  if (kind === 'strips') { quad('R1', -2.4, 0.6, 0.5, 6); quad('R2', -1.6, 0.6, 0.25, 6); }
  if (kind === 'window') { for (const [x, z] of [[-1.6, 2.0], [-0.55, 2.0], [-1.6, 0.95], [-0.55, 0.95]]) quad('W', x, z, 0.95, 0.95); }
  if (kind === 'glint') {
    bpy.ops.mesh.primitive_uv_sphere_add({ radius: 0.35, location: [-1.9, -6, 2.4] }); const g = C.active_object; g.data.materials.append(em); objs.push(g);
    quad('Low', 0.8, -2.6, 6, 0.5);
  }
  if (kind === 'L' || kind === 'Lring') {
    bpy.ops.mesh.primitive_plane_add({ size: 1, location: [0.5, 0.2, 5.5] });
    let q = C.active_object; q.scale = [12, 3, 1]; q.data.materials.append(em); objs.push(q);
    bpy.ops.mesh.primitive_plane_add({ size: 1, location: [-5.5, 0.4, 0.2], rotation: [0, Math.PI / 2, 0] });
    q = C.active_object; q.scale = [12, 3, 1]; q.data.materials.append(em); objs.push(q);
    if (params.rim) {
      const em2 = em.copy(); em2.node_tree.nodes.get('Emission').inputs.get('Strength').default_value = (params.rs || 6) * params.rim;
      bpy.ops.mesh.primitive_plane_add({ size: 1, location: [5.5, 0.4, 0.2], rotation: [0, Math.PI / 2, 0] });
      let r2 = C.active_object; r2.scale = [12, 3, 1]; r2.data.materials.append(em2); objs.push(r2);
      bpy.ops.mesh.primitive_plane_add({ size: 1, location: [0.5, 0.2, -5.5] });
      r2 = C.active_object; r2.scale = [12, 3, 1]; r2.data.materials.append(em2); objs.push(r2);
    }
    if (kind === 'Lring') {
      const rp = params.ring || [1.6, 0.12, -1.4, -0.3]; bpy.ops.mesh.primitive_torus_add({ major_radius: rp[0], minor_radius: rp[1], location: [rp[2], -6, rp[3]], rotation: [Math.PI / 2, 0, 0] });
      const r = C.active_object; r.data.materials.append(em); objs.push(r);
    }
  }
  if (kind === 'ring') {
    bpy.ops.mesh.primitive_torus_add({ major_radius: 1.6, minor_radius: 0.12, location: [-0.4, -6, 1.0], rotation: [Math.PI / 2, 0, 0] });
    const r = C.active_object; r.data.materials.append(em); objs.push(r);
  }
  const dx = params.rdx || 0, dz = params.rdz || 0;
  for (const q of objs) { q.location.x += dx; q.location.z += dz; }
  if (params.glassOnly) {
    const gc = D.collections.new('GlassOnly'); const dome = D.objects.get('Dome'); if (dome) gc.objects.link(dome);
    for (const q of objs) { q.light_linking.receiver_collection = gc; }
  }
  for (const q of objs) { q.visible_camera = false; q.visible_diffuse = false; q.visible_transmission = false; q.visible_volume_scatter = false; q.visible_shadow = false; }
}
if (params.refl) await reflector(params.refl);
S.world = D.worlds.new('W'); S.world.use_nodes = true;
{
  const wt = S.world.node_tree, bg = wt.nodes.get('Background');
  const tc = wt.nodes.new('ShaderNodeTexCoord'), sx = wt.nodes.new('ShaderNodeSeparateXYZ'), mr = wt.nodes.new('ShaderNodeMapRange'), cr = wt.nodes.new('ShaderNodeValToRGB');
  wt.links.new(tc.outputs.get('Normal'), sx.inputs.get('Vector'));
  wt.links.new(sx.outputs.get('Z'), mr.inputs[0]);
  mr.inputs.get('From Min').default_value = -1; mr.inputs.get('From Max').default_value = 1;
  wt.links.new(mr.outputs[0], cr.inputs.get('Fac'));
  const el = cr.color_ramp.elements;
  el[0].position = 0.0; el[0].color = [0.015, 0.016, 0.018, 1];
  el[1].position = 1.0; el[1].color = [0.75, 0.77, 0.8, 1];
  const e2 = el.new(0.5); e2.color = [0.06, 0.062, 0.07, 1];
  const e3 = el.new(0.62); e3.color = [0.32, 0.33, 0.36, 1];
  wt.links.new(cr.outputs.get('Color'), bg.inputs.get('Color'));
  bg.inputs.get('Strength').default_value = params.env ?? 0.8;
}

const camd = D.cameras.new('Cam'); camd.lens = 120;
const cam = D.objects.new('Cam', camd); S.collection.objects.link(cam);
cam.location = [0, -14, 0]; cam.rotation_euler = [Math.PI / 2, 0, 0];
S.camera = cam;
S.render.engine = 'CYCLES'; S.cycles.device = 'GPU'; S.cycles.samples = params.samples || 96; S.cycles.use_denoising = true;
S.render.film_transparent = true;
S.view_settings.view_transform = 'AgX'; S.view_settings.look = 'AgX - Medium High Contrast';
const t = D.node_groups.new('Comp', 'CompositorNodeTree');
t.interface.new_socket({ name: 'Image', in_out: 'OUTPUT', socket_type: 'NodeSocketColor' });
const rl = t.nodes.new('CompositorNodeRLayers'), out = t.nodes.new('NodeGroupOutput'), gl = t.nodes.new('CompositorNodeGlare');
gl.inputs.get('Type').default_value = 'Bloom'; gl.inputs.get('Size').default_value = 0.3; { const st = gl.inputs.get('Strength'); if (st) st.default_value = 0.5; }
for (const k of ['Threshold', 'Highlights Threshold']) { const i = gl.inputs.get(k); if (i) i.default_value = 1.3; }
t.links.new(rl.outputs.get('Image'), gl.inputs.get('Image')); t.links.new(gl.outputs.get('Image'), out.inputs.get('Image'));
t.links.new(rl.outputs.get('Alpha'), out.inputs.get('Image')) && null;
S.compositing_node_group = t;
// keep bloom but preserve the slab alpha: SetAlpha after glare
{
  const sa = t.nodes.new('CompositorNodeSetAlpha');
  for (const l of Array.from(t.links)) if (l.to_node === out) t.links.remove(l);
  t.links.new(gl.outputs.get('Image'), sa.inputs.get('Image'));
  t.links.new(rl.outputs.get('Alpha'), sa.inputs.get('Alpha'));
  t.links.new(sa.outputs.get('Image'), out.inputs.get('Image'));
}
C.view_layer.update();
S.cycles.transmission_bounces = 16; S.cycles.max_bounces = 16;
await ba.camera.fit({ objects: ['Slab'], fill: 0.9, apply: true });
await ba.session.save({ path: params.blend });
await ba.render.frame({ path: params.out, attach: 'none' });
return { out: params.out };
