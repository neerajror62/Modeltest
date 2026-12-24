use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub enum Quantization {
    Q4KM,
    Q8_0,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModelHandle {
    pub id: String,
    pub quantization: Quantization,
    pub estimated_ram_mb: u32,
    pub read_only: bool,
}

/// Strictly read-only quantized base loader that NEVER auto-starts.
pub struct QuantizedModelLoader {
    active: Option<ModelHandle>,
    scratch: Vec<u8>,
}

impl Default for QuantizedModelLoader {
    fn default() -> Self {
        Self::new()
    }
}

impl QuantizedModelLoader {
    pub fn new() -> Self {
        Self {
            active: None,
            scratch: Vec::new(),
        }
    }

    pub fn load_manual(&mut self, quant: Quantization, max_ram_mb: u32, manual_on: bool) -> Result<&ModelHandle, String> {
        if !manual_on {
            return Err("Auto-start forbidden: model loads only on explicit manual On.".into());
        }
        let (id, est_mb) = match quant {
            Quantization::Q4KM => ("frozen-base-q4km", 320),
            Quantization::Q8_0 => ("frozen-base-q8_0", 640),
        };
        if est_mb > max_ram_mb {
            return Err(format!("Model {id} needs {est_mb} MB > cap {max_ram_mb} MB."));
        }
        self.scratch = vec![0x5A; 1024];
        self.active = Some(ModelHandle {
            id: id.into(),
            quantization: quant,
            estimated_ram_mb: est_mb,
            read_only: true,
        });
        Ok(self.active.as_ref().unwrap())
    }

    pub fn shutdown_and_zero(&mut self) -> usize {
        let len = self.scratch.len();
        for byte in &mut self.scratch {
            *byte = 0;
        }
        self.scratch.clear();
        self.active = None;
        len
    }
}
