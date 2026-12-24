// A flight through a tunnel of rings, written as on Shadertoy.

mat2 turn(float a) {
    return mat2(cos(a), -sin(a), sin(a), cos(a));
}

vec2 path(float z) {
    return vec2(sin(z * 0.25) * 1.2, cos(z * 0.19) * 0.8);
}

float scene(vec3 p) {
    p.xy -= path(p.z);
    float wall = 1.6 - length(p.xy);
    p.xy = turn(p.z * 0.15) * p.xy;
    float ribs = length(vec2(length(p.xy) - 1.5, mod(p.z, 1.6) - 0.8)) - 0.12;
    return min(wall, ribs);
}

void mainImage(out vec4 fragColor, in vec2 fragCoord) {
    vec2 uv = (2.0 * fragCoord - iResolution.xy) / iResolution.y;
    float z = iTime * 2.5;
    vec3 eye = vec3(path(z), z);
    vec3 to = normalize(vec3(path(z + 2.0), z + 2.0) - eye);
    vec3 side = normalize(cross(vec3(0.0, 1.0, 0.0), to));
    vec3 ray = normalize(uv.x * side + uv.y * cross(to, side) + 1.4 * to);

    float far = 0.0;
    float glow = 0.0;
    for (int i = 0; i < 90; i++) {
        float d = scene(eye + ray * far);
        if (d < 0.002 || far > 30.0) break;
        glow += 0.012 / (0.03 + d * d * 8.0);
        far += d * 0.7;
    }
    vec3 p = eye + ray * far;
    vec2 e = vec2(0.003, 0.0);
    vec3 n = normalize(vec3(
        scene(p + e.xyy) - scene(p - e.xyy),
        scene(p + e.yxy) - scene(p - e.yxy),
        scene(p + e.yyx) - scene(p - e.yyx)));
    // The ribs glow orange, and the wall is a dark blue.
    float rib = smoothstep(0.35, 0.1, abs(mod(p.z, 1.6) - 0.8));
    vec3 tint = mix(vec3(0.03, 0.09, 0.2), vec3(1.0, 0.42, 0.1), rib);
    float light = 0.15 + max(0.0, dot(n, -ray));
    float pulse = 0.6 + 0.4 * sin(p.z * 0.8 - iTime * 4.0);
    vec3 col = tint * light * mix(1.0, pulse, rib) + vec3(0.9, 0.35, 0.12) * glow * 0.012;
    fragColor = vec4(pow(col * exp(-far * 0.13), vec3(0.6)), 1.0);
}
