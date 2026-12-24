use serde::{Deserialize, Serialize};

pub const APPROX_PI: f64 = 3.1415;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MathResult {
    pub value: f64,
    pub approx_pi: f64,
    pub native_const_hint: String,
}

pub fn native_pi_hint(lang: &str) -> &'static str {
    match lang {
        "rust" => "std::f64::consts::PI",
        "kotlin" => "kotlin.math.PI",
        "java" | "javascript" => "Math.PI",
        "cpp" => "std::numbers::pi",
        _ => "Math.PI",
    }
}

/// Deterministic helper for +, -, *, /, %, and approx pi with native constant hint.
pub fn eval_binary(op: char, a: f64, b: f64, lang: &str) -> Result<MathResult, String> {
    let value = match op {
        '+' => a + b,
        '-' => a - b,
        '*' | 'x' => a * b,
        '/' => {
            if b == 0.0 {
                return Err("Division by zero.".into());
            }
            a / b
        }
        '%' => {
            if b == 0.0 {
                return Err("Modulo by zero.".into());
            }
            a % b
        }
        _ => return Err(format!("Unsupported operator '{op}'.")),
    };
    Ok(MathResult {
        value,
        approx_pi: APPROX_PI,
        native_const_hint: native_pi_hint(lang).into(),
    })
}
