struct Camera { matrix: mat4x4<f32>, eye: vec4<f32>, lights: array<vec4<f32>, 8> }
@group(0) @binding(0) var<uniform> camera: Camera;
@group(0) @binding(1) var atlas: texture_2d<f32>;
@group(0) @binding(2) var atlas_sampler: sampler;

struct Vertex {
    @location(0) position: vec3<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) color: vec4<f32>,
}
struct Fragment {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) color: vec4<f32>,
    @location(2) world: vec3<f32>,
}
@vertex fn vertex(v: Vertex) -> Fragment {
    var f: Fragment;
    f.clip = camera.matrix * vec4<f32>(v.position, 1.0);
    f.uv = v.uv;
    f.color = v.color;
    f.world = v.position;
    return f;
}
@fragment fn fragment(f: Fragment) -> @location(0) vec4<f32> {
    if f.color.a < 0.005 { discard; }
    let normal = abs(normalize(cross(dpdx(f.world), dpdy(f.world))));
    var surface = f.world.xz;
    if normal.x > normal.y && normal.x > normal.z { surface = f.world.zy; }
    else if normal.z > normal.y { surface = f.world.xy; }
    var color = f.color.rgb;
    let water = f.uv.x < -4.5;
    let emissive = f.uv.x < -3.5 && !water;
    if emissive {
        return vec4<f32>(color, f.color.a);
    } else if water {
        color *= 0.98 + 0.02 * sin(f.world.z * 1.7 + sin(f.world.x * 0.13));
    } else if f.uv.x >= 0.0 {
        let texel = textureSampleLevel(atlas, atlas_sampler, f.uv, 0.0);
        if texel.a < 0.5 { discard; }
        color *= texel.rgb / max(texel.a, 0.001);
    } else if f.uv.x < -2.5 {
        let grain = fract(sin(dot(floor(f.world * 7.0), vec3<f32>(12.9898,78.233,37.719))) * 43758.5453);
        color *= 0.84 + grain * 0.22;
    } else if f.uv.x < -1.5 {
        color *= 0.94 + 0.06 * sin((surface.x + surface.y * 0.07) * 45.0);
    } else {
        var masonry = surface * vec2<f32>(1.0, 2.0);
        masonry.x += fract(floor(masonry.y) * 0.5);
        let cell = floor(masonry);
        let variation = fract(sin(dot(cell, vec2<f32>(12.9898, 78.233))) * 43758.5453);
        let edge = min(fract(masonry), 1.0 - fract(masonry));
        let seam = smoothstep(0.0, 0.035, min(edge.x, edge.y));
        color *= (0.86 + variation * 0.14) * (0.68 + 0.32 * seam);
    }
    if camera.eye.w > 1.5 {
        if f.uv.x < 0.0 { color *= vec3<f32>(1.12,1.10,1.04); }
        color = mix(color,vec3<f32>(0.48,0.67,0.82),1.0-exp(-length(f.world-camera.eye.xyz)*0.006));
    } else if camera.eye.w > 0.5 {
        let distance = length(f.world - camera.eye.xyz);
        // A broad, readable ambient fill preserves the stone colors between torches.
        var light = vec3<f32>(1.36, 1.32, 1.25);
        for (var i = 0; i < 8; i++) {
            let delta = camera.lights[i].xyz - f.world;
            let radius = max(0.0, 1.0 - length(delta) / 6.5);
            // Restrict each lamp to its floor so light does not bleed through ceilings.
            let same_floor = (1.0 - smoothstep(2.5, 3.5, abs(delta.y)));
            light += vec3<f32>(0.85, 0.42, 0.12) * radius * radius * camera.lights[i].w * same_floor;
        }
        // Sprites already carry their authored lighting; preserve the pixel palette.
        if f.uv.x < 0.0 { color *= light; }
        color = mix(color, vec3<f32>(0.11, 0.12, 0.15), 1.0 - exp(-distance * 0.012));
    }
    return vec4<f32>(color, f.color.a);
}
