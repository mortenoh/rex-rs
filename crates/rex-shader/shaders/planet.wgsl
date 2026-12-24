// A planet with clouds, found by following rays. Move the pointer to move the sun.

fn hash(p: vec3f) -> f32 {
    let q = vec3u(vec3i(p)) * vec3u(1597334673u, 3812015801u, 2798796415u);
    return f32((q.x ^ q.y ^ q.z) * 1597334673u) / 4294967295.0;
}

fn noise(p: vec3f) -> f32 {
    let i = floor(p);
    let f = fract(p);
    let u = f * f * (3.0 - 2.0 * f);
    let a = mix(hash(i), hash(i + vec3f(1.0, 0.0, 0.0)), u.x);
    let b = mix(hash(i + vec3f(0.0, 1.0, 0.0)), hash(i + vec3f(1.0, 1.0, 0.0)), u.x);
    let c = mix(hash(i + vec3f(0.0, 0.0, 1.0)), hash(i + vec3f(1.0, 0.0, 1.0)), u.x);
    let d = mix(hash(i + vec3f(0.0, 1.0, 1.0)), hash(i + vec3f(1.0, 1.0, 1.0)), u.x);
    return mix(mix(a, b, u.y), mix(c, d, u.y), u.z);
}

fn layers(start: vec3f) -> f32 {
    var p = start;
    var sum = 0.0;
    var part = 0.5;
    for (var i = 0; i < 6; i++) {
        sum += part * noise(p);
        p = p.yzx * 2.03 + 1.7;
        part *= 0.5;
    }
    return sum;
}

fn color(at: vec2f) -> vec3f {
    var p = (2.0 * at - scene.size) / scene.size.y;
    p.y = -p.y;
    let pointer = (2.0 * scene.mouse - scene.size) / scene.size.y;
    let sun = normalize(vec3f(pointer.x + 0.6, 0.4 - pointer.y, 0.9));
    let far = length(p);
    let radius = 0.75;
    let stars = pow(hash(vec3f(floor(at / 2.0), 1.0)), 400.0);
    let glow = pow(max(0.0, 1.0 - abs(far - radius) * 3.5), 4.0) * max(0.15, dot(sun.xy, p) + 0.5);
    var out = vec3f(stars) + vec3f(0.25, 0.5, 1.0) * glow * 0.6;
    if far < radius {
        let normal = vec3f(p, sqrt(radius * radius - far * far)) / radius;
        let turn = scene.time * 0.12;
        let place = vec3f(
            normal.x * cos(turn) + normal.z * sin(turn),
            normal.y,
            normal.z * cos(turn) - normal.x * sin(turn),
        );
        let height = layers(place * 2.2 + 7.0);
        let land = smoothstep(0.5, 0.53, height);
        let ground = mix(vec3f(0.16, 0.34, 0.12), vec3f(0.55, 0.45, 0.3), smoothstep(0.53, 0.68, height));
        let sea = mix(vec3f(0.01, 0.05, 0.16), vec3f(0.03, 0.2, 0.36), smoothstep(0.3, 0.5, height));
        let ice = smoothstep(0.93, 1.0, abs(place.y) + height * 0.2);
        let clouds = smoothstep(0.48, 0.75, layers(place * 3.5 + scene.time * 0.03));
        var surface = mix(mix(sea, ground, land), vec3f(0.9), ice);
        let light = max(0.0, dot(normal, sun));
        let shine = pow(max(0.0, reflect(-sun, normal).z), 30.0) * (1.0 - land) * (1.0 - clouds);
        surface = mix(surface, vec3f(1.0), clouds * 0.85) * (light * 1.25 + 0.02) + shine * 0.5;
        let air = pow(1.0 - normal.z, 3.0) * light;
        out = surface + vec3f(0.2, 0.45, 0.9) * air;
    }
    return pow(clamp(out, vec3f(0.0), vec3f(1.0)), vec3f(0.4545));
}
