//! Allocation-free kernels that reuse caller-owned transformer scratch slices.

const CHUNK: usize = 256;

#[derive(Clone, Copy)]
pub enum Activation {
    Identity,
    Silu,
}

#[derive(Clone, Copy)]
pub struct NormActivation {
    pub epsilon: f32,
    pub activation: Activation,
}

fn activate(x: f64, mode: Activation) -> f64 {
    match mode {
        Activation::Identity => x,
        Activation::Silu if x >= 0.0 => x / (1.0 + (-x).exp()),
        Activation::Silu => x * x.exp() / (1.0 + x.exp()),
    }
}

fn finite(value: f64) -> Result<f32, String> {
    let result = value as f32;
    if result.is_finite() {
        Ok(result)
    } else {
        Err("Kernel value exceeds numeric bounds.".into())
    }
}

pub fn norm_activation(
    descriptor: NormActivation,
    input: &[f32],
    scale: &[f32],
    output: &mut [f32],
) -> Result<(), String> {
    if input.is_empty()
        || input.len() != scale.len()
        || input.len() != output.len()
        || !descriptor.epsilon.is_finite()
        || descriptor.epsilon <= 0.0
    {
        return Err("Invalid RMS normalization dimensions or epsilon.".into());
    }
    let sum: f64 = input
        .chunks(CHUNK)
        .flat_map(|chunk| chunk.iter())
        .map(|&x| f64::from(x).powi(2))
        .sum();
    if !sum.is_finite() {
        return Err("Invalid normalization input.".into());
    }
    let norm = (sum / input.len() as f64 + f64::from(descriptor.epsilon))
        .sqrt()
        .recip();
    for ((xs, scales), dest) in input
        .chunks(CHUNK)
        .zip(scale.chunks(CHUNK))
        .zip(output.chunks_mut(CHUNK))
    {
        for ((&x, &s), out) in xs.iter().zip(scales).zip(dest) {
            *out = finite(activate(
                f64::from(x) * norm * f64::from(s),
                descriptor.activation,
            ))?;
        }
    }
    Ok(())
}

pub fn swiglu_in_place(gate: &mut [f32], up: &[f32]) -> Result<(), String> {
    if gate.len() != up.len() {
        return Err("Activation dimensions do not match.".into());
    }
    for (target, other) in gate.chunks_mut(CHUNK).zip(up.chunks(CHUNK)) {
        for (g, &u) in target.iter_mut().zip(other) {
            *g = finite(activate(f64::from(*g), Activation::Silu) * f64::from(u))?;
        }
    }
    Ok(())
}

pub fn project(matrix: &[f32], input: &[f32], output: &mut [f32]) -> Result<(), String> {
    let cols = input.len();
    if cols == 0 || output.len().checked_mul(cols) != Some(matrix.len()) {
        return Err("Projection dimensions do not match.".into());
    }
    for (row, dest) in matrix.chunks_exact(cols).zip(output) {
        let acc = row
            .chunks(CHUNK)
            .zip(input.chunks(CHUNK))
            .flat_map(|(weights, values)| weights.iter().zip(values))
            .map(|(&weight, &value)| f64::from(weight) * f64::from(value))
            .sum();
        *dest = finite(acc)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rms_norm_survives_large_finite_activations() {
        let mut out = [0.0; 2];
        norm_activation(
            NormActivation {
                epsilon: 0.001,
                activation: Activation::Identity,
            },
            &[f32::MAX, -f32::MAX],
            &[1.0; 2],
            &mut out,
        )
        .unwrap();
        assert_eq!(out, [1.0, -1.0]);
        assert!(project(&[f32::MAX], &[2.0], &mut out[..1]).is_err());
    }
}
