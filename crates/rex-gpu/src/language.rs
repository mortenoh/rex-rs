use std::error::Error;
use std::path::Path;

use wgpu::naga;
use wgpu::naga::valid::{Capabilities, ValidationFlags, Validator};

/// The language a shader is written in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Language {
    /// With a function `fn color(at: vec2f) -> vec3f`. It can use the variable `scene`.
    #[default]
    Wgsl,
    /// With a function `void mainImage(out vec4 color, in vec2 at)`, as on Shadertoy.
    Glsl,
}

/// The extensions of shader files.
const WGSL: [&str; 1] = ["wgsl"];
const GLSL: [&str; 4] = ["glsl", "frag", "fs", "shadertoy"];

impl Language {
    /// Tells the language from the extension of a file.
    pub fn of(path: &Path) -> Option<Self> {
        let extension = path.extension()?.to_str()?.to_lowercase();
        if WGSL.contains(&extension.as_str()) {
            Some(Self::Wgsl)
        } else {
            GLSL.contains(&extension.as_str()).then_some(Self::Glsl)
        }
    }

    /// Tells the language from the text.
    pub fn guess(source: &str) -> Self {
        if source.contains("mainImage") {
            Self::Glsl
        } else {
            Self::Wgsl
        }
    }
}

/// What is wrong with a shader.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Problem {
    /// The line in the author's text, starting at 1.
    pub line: Option<u32>,
    pub text: String,
}

impl std::fmt::Display for Problem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if let Some(line) = self.line {
            write!(f, "Line {line}: ")?;
        }
        f.write_str(&self.text)
    }
}

impl From<String> for Problem {
    fn from(text: String) -> Self {
        Self { line: None, text }
    }
}

/// One triangle that covers the whole picture.
pub(crate) const VERTEX: &str = "
@vertex
fn rex_vertex(@builtin(vertex_index) i: u32) -> @builtin(position) vec4f {
    return vec4f(f32(i & 1u) * 4.0 - 1.0, f32(i >> 1u) * 4.0 - 1.0, 0.0, 1.0);
}
";

/// Follows the author's text, because the order does not matter in WGSL and the line
/// numbers then stay the same.
const AFTER_WGSL: &str = "
struct Scene {
    size: vec2f,
    mouse: vec2f,
    drag: vec2f,
    click: vec2f,
    time: f32,
    delta: f32,
    frame: f32,
    pressed: f32,
}
@group(0) @binding(0) var<uniform> scene: Scene;
@fragment
fn rex_fragment(@builtin(position) at: vec4f) -> @location(0) vec4f {
    return vec4f(color(at.xy), 1.0);
}
";

const BEFORE_GLSL: &str = "#version 450
layout(set = 0, binding = 0, std140) uniform RexScene {
    vec2 rex_size;
    vec2 rex_mouse;
    vec2 rex_drag;
    vec2 rex_click;
    float rex_time;
    float rex_delta;
    float rex_frame;
    float rex_pressed;
};
layout(location = 0) out vec4 rex_color;
#define iResolution vec3(rex_size, 1.0)
#define iTime rex_time
#define iGlobalTime rex_time
#define iTimeDelta rex_delta
#define iFrameRate (1.0 / max(rex_delta, 0.0001))
#define iFrame int(rex_frame)
#define iMouse vec4(rex_drag.x, rex_size.y - rex_drag.y, rex_click.x * (rex_pressed * 2.0 - 1.0), rex_click.y - rex_size.y)
";

/// Shadertoy counts rows from the bottom.
const AFTER_GLSL: &str = "
void main() {
    vec4 color = vec4(0.0, 0.0, 0.0, 1.0);
    mainImage(color, vec2(gl_FragCoord.x, rex_size.y - gl_FragCoord.y));
    rex_color = vec4(color.rgb, 1.0);
}
";

/// Lines of the author's text that only make sense elsewhere.
fn is_foreign(line: &str) -> bool {
    let line = line.trim_start();
    line.starts_with("#version") || line.starts_with("precision ")
}

/// Checks a shader without a GPU, and prepares it for one.
pub fn check(source: &str, language: Language) -> Result<naga::Module, Problem> {
    let (text, before) = match language {
        Language::Wgsl => {
            if !source.contains("fn color") {
                return Err(Problem {
                    line: None,
                    text: "The shader needs a function: fn color(at: vec2f) -> vec3f".into(),
                });
            }
            (format!("{source}{AFTER_WGSL}"), 0)
        }
        Language::Glsl => {
            let channel = source.lines().position(|l| {
                let code = l.split("//").next().unwrap_or_default();
                code.contains("iChannel")
            });
            if let Some(line) = channel {
                return Err(Problem {
                    line: Some(line as u32 + 1),
                    text: "Pictures and sound (iChannel) are not supported".into(),
                });
            }
            if !source.contains("mainImage") {
                return Err(Problem {
                    line: None,
                    text: "The shader needs a function: void mainImage(out vec4 color, in vec2 at)"
                        .into(),
                });
            }
            let own: Vec<_> = source
                .lines()
                .map(|l| if is_foreign(l) { "" } else { l })
                .collect();
            let text = format!("{BEFORE_GLSL}{}{AFTER_GLSL}", own.join("\n"));
            (text, BEFORE_GLSL.lines().count() as u32)
        }
    };
    let last = source.lines().count() as u32;
    let line = |at: Option<naga::SourceLocation>| {
        let line = at?.line_number.checked_sub(before)?;
        (1..=last).contains(&line).then_some(line)
    };
    let module = match language {
        Language::Wgsl => naga::front::wgsl::parse_str(&text).map_err(|e| Problem {
            line: line(e.location(&text)),
            text: sentence(e.message()),
        })?,
        Language::Glsl => {
            let options = naga::front::glsl::Options::from(naga::ShaderStage::Fragment);
            let parsed = naga::front::glsl::Frontend::default().parse(&options, &text);
            parsed.map_err(|all| {
                let first = all.errors.first();
                Problem {
                    line: first.and_then(|e| line(Some(e.meta.location(&text)))),
                    text: first.map_or_else(|| all.to_string(), |e| sentence(&e.kind.to_string())),
                }
            })?
        }
    };
    Validator::new(ValidationFlags::all(), Capabilities::empty())
        .validate(&module)
        .map_err(|e| {
            // The last cause says what is really wrong.
            let mut cause: &dyn Error = e.as_inner();
            while let Some(next) = cause.source() {
                cause = next;
            }
            Problem {
                line: line(e.location(&text)),
                text: sentence(&cause.to_string()),
            }
        })?;
    Ok(module)
}

fn sentence(text: &str) -> String {
    let mut chars = text.trim().chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => "Unknown error".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_languages_are_accepted() {
        let wgsl =
            "fn color(at: vec2f) -> vec3f { return vec3f(at / scene.size, sin(scene.time)); }";
        check(wgsl, Language::Wgsl).unwrap();
        let glsl = "#version 300 es\nprecision highp float;\n\
            void mainImage(out vec4 fragColor, in vec2 fragCoord) {\n\
            vec2 uv = fragCoord / iResolution.xy;\n\
            vec3 col = 0.5 + 0.5 * cos(iTime + uv.xyx + vec3(0, 2, 4));\n\
            if (iMouse.z > 0.0 && iFrame > 3) col *= length(iMouse.xy / iResolution.xy);\n\
            fragColor = vec4(col, 1.0);\n}";
        check(glsl, Language::Glsl).unwrap();
        assert_eq!(Language::guess(glsl), Language::Glsl);
        assert_eq!(Language::guess(wgsl), Language::Wgsl);
        assert_eq!(Language::of(Path::new("a/B.FRAG")), Some(Language::Glsl));
        assert_eq!(Language::of(Path::new("a/b.txt")), None);
    }

    #[test]
    fn problems_name_the_line_of_the_author() {
        let wrong = |source: &str, language| check(source, language).unwrap_err();
        let p = wrong(
            "// one\nfn color(at: vec2f) -> vec3f {\n  return vec3f(nothing);\n}",
            Language::Wgsl,
        );
        assert_eq!(p.line, Some(3), "{p}");
        assert!(p.text.contains("nothing"), "{p}");
        let p = wrong(
            "// one\nvoid mainImage(out vec4 c, in vec2 at) {\n  c = vec4(nothing);\n}",
            Language::Glsl,
        );
        assert_eq!(p.line, Some(3), "{p}");
        assert!(p.text.contains("nothing"), "{p}");
        let p = wrong(
            "fn color(at: vec2f) -> vec3f { return at; }",
            Language::Wgsl,
        );
        assert_eq!(p.line, Some(1), "{p}");
        let p = wrong("fn other() {}", Language::Wgsl);
        assert!(p.to_string().starts_with("The shader needs"), "{p}");
        let p = wrong(
            "void mainImage(out vec4 c, in vec2 at) {\n c = texture(iChannel0, at);\n}",
            Language::Glsl,
        );
        assert_eq!(p.line, Some(2), "{p}");
    }
}
