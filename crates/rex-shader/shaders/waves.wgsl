// Soft bands of color that flow through each other.

fn color(at: vec2f) -> vec3f {
    // From -1 to 1, with the same scale in both directions.
    var p = (2.0 * at - scene.size) / scene.size.y;
    let t = scene.time * 0.35;
    for (var i = 1; i < 6; i++) {
        let n = f32(i);
        p += vec2f(0.55 / n * sin(n * p.y * 1.7 + t + 0.3 * n), 0.4 / n * cos(n * p.x * 1.5 + t));
    }
    let mixed = 0.5 + 0.5 * sin(p.x + p.y + vec3f(0.0, 0.7, 1.6));
    return mixed * mixed * vec3f(0.35, 0.7, 1.1) + 0.04;
}
