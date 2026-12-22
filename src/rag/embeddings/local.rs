use std::path::Path;
use std::sync::Mutex;

use fastembed::{
    EmbeddingModel, InitOptionsUserDefined, Pooling, Qwen3TextEmbedding, TextEmbedding,
    TextInitOptions, TokenizerFiles, UserDefinedEmbeddingModel,
};
use hf_hub::api::sync::ApiBuilder;

use crate::config::models::EmbeddingSettings;
use crate::error::AppError;
use crate::rag::embeddings::{Embedder, truncate_and_normalize};

enum LocalEngine {
    Onnx(Mutex<TextEmbedding>),
    Qwen3(Box<Mutex<Qwen3TextEmbedding>>),
}

/// Local embedding backend supporting:
/// - curated `fastembed` presets (EmbeddingGemma 300M / Q4, BGE-M3, Qwen3-Embedding-0.6B)
/// - custom Hugging Face ONNX repositories downloaded at runtime into `cache_dir`
pub struct LocalEmbedder {
    engine: LocalEngine,
    query_prompt: String,
    document_prompt: String,
    truncate_dim: usize,
    dim: usize,
}

impl LocalEmbedder {
    pub fn load(
        settings: &EmbeddingSettings,
        hf_token: &str,
        cache_dir: &Path,
    ) -> Result<Self, AppError> {
        std::fs::create_dir_all(cache_dir)
            .map_err(|e| AppError::Internal(format!("failed to create model cache dir: {e}")))?;

        let engine = if settings.backend == "hf_onnx" {
            load_custom_hf_onnx(settings, hf_token, cache_dir)?
        } else if settings
            .model_id
            .eq_ignore_ascii_case("Qwen/Qwen3-Embedding-0.6B")
        {
            let model = Qwen3TextEmbedding::from_hf(
                &settings.model_id,
                &candle_core::Device::Cpu,
                candle_core::DType::F32,
                512,
            )
            .map_err(|e| {
                AppError::BadRequest(format!("failed to load Qwen3 embedding model: {e}"))
            })?;
            LocalEngine::Qwen3(Box::new(Mutex::new(model)))
        } else {
            let preset = match settings.model_id.as_str() {
                "google/embeddinggemma-300m" => EmbeddingModel::EmbeddingGemma300M,
                "google/embeddinggemma-300m-q4" => EmbeddingModel::EmbeddingGemma300MQ4,
                "BAAI/bge-m3" => EmbeddingModel::BGEM3,
                other => {
                    return Err(AppError::BadRequest(format!(
                        "Unknown preset embedding model '{other}'. Use 'hf_onnx' for custom Hugging Face repos."
                    )));
                }
            };
            let mut opts = TextInitOptions::new(preset)
                .with_cache_dir(cache_dir.to_path_buf())
                .with_show_download_progress(false);
            if settings.cpu_threads > 0 {
                opts = opts.with_intra_threads(settings.cpu_threads);
            }
            let model = TextEmbedding::try_new(opts).map_err(|e| {
                AppError::BadRequest(format!("failed to load fastembed preset: {e}"))
            })?;
            LocalEngine::Onnx(Mutex::new(model))
        };

        // Probe dimension once using a tiny input so callers know vector width up front.
        let mut instance = Self {
            engine,
            query_prompt: settings.query_prompt.clone(),
            document_prompt: settings.document_prompt.clone(),
            truncate_dim: settings.truncate_dim,
            dim: 0,
        };
        let probe = instance.embed_query("dimension probe")?;
        instance.dim = probe.len();
        Ok(instance)
    }

    fn run_batch(&self, texts: &[String], prompt: &str) -> Result<Vec<Vec<f32>>, AppError> {
        if texts.is_empty() {
            return Ok(Vec::new());
        }
        let prefixed: Vec<String> = texts.iter().map(|t| format!("{prompt}{t}")).collect();
        let raw = match &self.engine {
            LocalEngine::Onnx(mutex) => {
                let mut model = mutex
                    .lock()
                    .map_err(|_| AppError::Internal("embedder mutex poisoned".into()))?;
                model
                    .embed(prefixed, None)
                    .map_err(|e| AppError::Internal(format!("ONNX embedding failed: {e}")))?
            }
            LocalEngine::Qwen3(mutex) => {
                let model = mutex
                    .lock()
                    .map_err(|_| AppError::Internal("qwen3 embedder mutex poisoned".into()))?;
                model
                    .embed(&prefixed)
                    .map_err(|e| AppError::Internal(format!("Qwen3 embedding failed: {e}")))?
            }
        };

        Ok(raw
            .into_iter()
            .map(|v| truncate_and_normalize(v, self.truncate_dim))
            .collect())
    }
}

impl Embedder for LocalEmbedder {
    fn embed_documents(&self, texts: &[String]) -> Result<Vec<Vec<f32>>, AppError> {
        self.run_batch(texts, &self.document_prompt)
    }

    fn embed_query(&self, text: &str) -> Result<Vec<f32>, AppError> {
        let mut batch = self.run_batch(&[text.to_string()], &self.query_prompt)?;
        batch
            .pop()
            .ok_or_else(|| AppError::Internal("embedder returned empty output".into()))
    }

    fn dim(&self) -> usize {
        self.dim
    }
}

fn load_custom_hf_onnx(
    settings: &EmbeddingSettings,
    hf_token: &str,
    cache_dir: &Path,
) -> Result<LocalEngine, AppError> {
    if settings.model_id.trim().is_empty() {
        return Err(AppError::BadRequest(
            "Hugging Face ONNX backend requires a repository ID".into(),
        ));
    }

    let mut builder = ApiBuilder::new().with_cache_dir(cache_dir.to_path_buf());
    if !hf_token.trim().is_empty() {
        builder = builder.with_token(Some(hf_token.trim().to_string()));
    }
    let api = builder
        .build()
        .map_err(|e| AppError::BadRequest(format!("failed to initialize hf-hub client: {e}")))?;
    let repo = api.model(settings.model_id.trim().to_string());

    let onnx_file_name = if settings.onnx_file.trim().is_empty() {
        "onnx/model_quantized.onnx"
    } else {
        settings.onnx_file.trim()
    };

    let onnx_path = repo
        .get(onnx_file_name)
        .map_err(|e| AppError::BadRequest(format!("failed to fetch {onnx_file_name}: {e}")))?;
    let tokenizer_path = repo
        .get("tokenizer.json")
        .map_err(|e| AppError::BadRequest(format!("failed to fetch tokenizer.json: {e}")))?;

    let read_optional = |name: &str| -> Vec<u8> {
        repo.get(name)
            .ok()
            .and_then(|p| std::fs::read(p).ok())
            .unwrap_or_default()
    };

    let tokenizer_files = TokenizerFiles {
        tokenizer_file: std::fs::read(&tokenizer_path)
            .map_err(|e| AppError::Internal(format!("failed to read tokenizer.json: {e}")))?,
        config_file: read_optional("config.json"),
        special_tokens_map_file: read_optional("special_tokens_map.json"),
        tokenizer_config_file: read_optional("tokenizer_config.json"),
    };

    let pooling = match settings.pooling.trim().to_ascii_lowercase().as_str() {
        "" | "mean" => Pooling::Mean,
        "cls" => Pooling::Cls,
        other => {
            return Err(AppError::BadRequest(format!(
                "Unsupported ONNX pooling mode '{other}'. Supported modes: 'mean', 'cls'."
            )));
        }
    };

    let onnx_bytes = std::fs::read(&onnx_path)
        .map_err(|e| AppError::Internal(format!("failed to read ONNX weights: {e}")))?;

    let mut user_model =
        UserDefinedEmbeddingModel::new(onnx_bytes, tokenizer_files).with_pooling(pooling);

    // Load optional external initializer data file (e.g. `onnx/model_quantized.onnx_data`).
    let ext_candidate = format!("{onnx_file_name}_data");
    if let Ok(ext_path) = repo.get(&ext_candidate)
        && let Ok(ext_bytes) = std::fs::read(&ext_path)
    {
        let file_name = std::path::Path::new(&ext_candidate)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("model.onnx_data")
            .to_string();
        user_model = user_model.with_external_initializer(file_name, ext_bytes);
    }
    let mut opts = InitOptionsUserDefined::new();
    if settings.cpu_threads > 0 {
        opts = opts.with_intra_threads(settings.cpu_threads);
    }

    let model = TextEmbedding::try_new_from_user_defined(user_model, opts).map_err(|e| {
        AppError::BadRequest(format!("failed to initialize custom ONNX model: {e}"))
    })?;
    Ok(LocalEngine::Onnx(Mutex::new(model)))
}
