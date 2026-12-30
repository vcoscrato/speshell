//! Choose the speech engine and download the local model, verified and staged.

use crate::core::{
    self, files, paths,
    settings::{self, DictationModel},
};
use std::{
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::Duration,
};

const PARAKEET_URL: &str = "https://huggingface.co/istupakov/parakeet-tdt-0.6b-v3-onnx/resolve/96a516af41686ac16739edcdf3f3292d8cab5789/";
const PARAKEET: &[(&str, u64, &str)] = &[
    ("encoder-model.int8.onnx", 652183999, "6139d2fa7e1b086097b277c7149725edbab89cc7c7ae64b23c741be4055aff09"),
    ("decoder_joint-model.int8.onnx", 18202004, "eea7483ee3d1a30375daedc8ed83e3960c91b098812127a0d99d1c8977667a70"),
    ("vocab.txt", 93939, "d58544679ea4bc6ac563d1f545eb7d474bd6cfa467f0a6e2c1dc1c7d37e3c35d"),
];

pub(super) enum Model {
    Gemini { key: String, vocabulary: String },
    Parakeet(Local),
}

/// A Parakeet model on this machine.
#[derive(Clone, PartialEq)]
pub(super) struct Local {
    pub dir: PathBuf,
    pub vocabulary: String,
}

impl Model {
    pub(super) fn selected() -> Self {
        let cfg = &settings::get().tools;
        let (key, vocabulary) = (cfg.dictation_api_key.trim().to_string(), cfg.dictation_vocabulary.clone());
        let default = if key.is_empty() { DictationModel::Parakeet } else { DictationModel::Gemini };
        match cfg.dictation_model.unwrap_or(default) {
            DictationModel::Gemini => Self::Gemini { key, vocabulary },
            DictationModel::Parakeet => Self::Parakeet(Local { dir: paths::data_dir().join("parakeet/tdt-v3-int8"), vocabulary }),
        }
    }

    pub(super) fn missing_dependency(&self) -> Option<&'static str> {
        (matches!(self, Self::Parakeet(_)) && !Path::new(super::parakeet::RUNTIME).is_file()).then_some("onnxruntime-cpu")
    }
}

impl Local {
    /// Downloads what is missing of the model.
    pub(super) async fn ensure(&self, progress: impl Fn(f32)) -> Result<(), String> {
        let total = PARAKEET.iter().map(|(_, size, _)| size).sum::<u64>() as f32;
        let mut done = 0;
        for &(name, size, hash) in PARAKEET {
            let path = self.dir.join(name);
            if !path.is_file() {
                download(&path, size, hash, |p| progress((done as f32 + size as f32 * p) / total)).await?;
            }
            done += size;
        }
        Ok(())
    }
}

async fn download(model: &Path, size: u64, hash: &str, on_progress: impl Fn(f32)) -> Result<(), String> {
    let name = model.file_name().unwrap().to_string_lossy();
    on_progress(0.0);
    let fail_dl = || format!("Couldn't download the speech model {name}.");
    let part = files::stage(model, []).map_err(|_| fail_dl())?;
    let mut cmd = Command::new("curl");
    cmd.args(["-L", "-f", "-s", "--connect-timeout", "30", "-o"]).arg(part.path()).arg(format!("{PARAKEET_URL}{name}"));
    let mut child =
        crate::core::with_pdeathsig(cmd).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).kill_on_drop(true).spawn().map_err(|_| fail_dl())?;
    let ended = loop {
        match core::within(Duration::from_millis(250), child.status()).await {
            Some(ended) => break ended,
            None => on_progress(part.as_file().metadata().map_or(0, |m| m.len()) as f32 / size as f32),
        }
    };
    if !ended.is_ok_and(|s| s.success()) {
        return Err(fail_dl());
    }
    let sum = core::command("sha256sum").arg(part.path()).output().await.map_err(|_| fail_dl())?;
    if !sum.status.success() || !sum.stdout.starts_with(hash.as_bytes()) {
        return Err(format!("The download of {name} failed verification. Try again."));
    }
    if let Err(e) = part.persist_noclobber(model)
        && !model.is_file()
    {
        return Err(format!("Couldn't save {name}: {}", e.error));
    }
    Ok(())
}
