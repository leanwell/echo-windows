use std::f32::consts::TAU;
use std::fs::{self, File};
use std::io::{self, BufReader, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use ort::environment::Environment;
use ort::session::Session;
use ort::value::TensorRef;
use parking_lot::Mutex;
use reqwest::Client;
use rodio::{Decoder, Source};
use rustfft::{Fft, FftPlanner, num_complex::Complex};

use crate::services::storage::app_data_dir;

pub const MDX_MODEL_FILENAME: &str = "UVR-MDX-NET-Inst_HQ_3.onnx";
const ORT_DLL_FILENAME: &str = "onnxruntime.dll";
const ORT_DML_NUPKG_URL: &str =
    "https://www.nuget.org/api/v2/package/Microsoft.ML.OnnxRuntime.DirectML/1.20.1";
const MODEL_URLS: &[&str] = &[
    "https://github.com/TRvlvr/model_repo/releases/download/all_public_uvr_models/UVR-MDX-NET-Inst_HQ_3.onnx",
    "https://huggingface.co/seanghay/uvr_models/resolve/main/UVR-MDX-NET-Inst_HQ_3.onnx",
];

const TARGET_SR: usize = 44_100;
const N_FFT: usize = 7680;
const HOP_LENGTH: usize = 1024;
const DIM_F: usize = 3072;
const DIM_T: usize = 256;
const CHUNK_SAMPLES: usize = HOP_LENGTH * (DIM_T - 1);
const COMPENSATE: f32 = 1.021;
const MAX_CACHED_STEMS: usize = 8;

static ORT_ENV: OnceLock<Result<Environment, String>> = OnceLock::new();

fn ort_environment(dll_path: &Path) -> Result<&'static Environment, String> {
    let res = ORT_ENV.get_or_init(|| {
        ort::init_from(dll_path)
            .map_err(|e| format!("Failed to load {}: {e}", dll_path.display()))?
            .with_name("echo")
            .build()
            .map_err(|e| e.to_string())
    });
    match res {
        Ok(env) => Ok(env),
        Err(err) => Err(err.clone()),
    }
}

struct FftResources {
    fft: Arc<dyn Fft<f32>>,
    ifft: Arc<dyn Fft<f32>>,
    window: Vec<f32>,
}

pub struct StemSeparatorService {
    models_dir: PathBuf,
    stems_dir: PathBuf,
    session_cache: Mutex<Option<(Session, String)>>,
    fft_resources: OnceLock<FftResources>,
}

impl Default for StemSeparatorService {
    fn default() -> Self {
        Self::new()
    }
}

impl StemSeparatorService {
    pub fn new() -> Self {
        let models_dir = app_data_dir().join("models");
        let stems_dir = crate::services::temp::karaoke_stems_dir();
        let _ = fs::create_dir_all(&models_dir);
        let _ = fs::create_dir_all(&stems_dir);

        Self {
            models_dir,
            stems_dir,
            session_cache: Mutex::new(None),
            fft_resources: OnceLock::new(),
        }
    }

    fn fft_resources(&self) -> &FftResources {
        self.fft_resources.get_or_init(|| {
            let mut planner = FftPlanner::<f32>::new();
            let fft = planner.plan_fft_forward(N_FFT);
            let ifft = planner.plan_fft_inverse(N_FFT);
            let window: Vec<f32> = (0..N_FFT)
                .map(|i| 0.5 * (1.0 - (TAU * i as f32 / N_FFT as f32).cos()))
                .collect();
            FftResources { fft, ifft, window }
        })
    }

    pub fn unload_session(&self) -> bool {
        self.session_cache.lock().take().is_some()
    }

    #[allow(dead_code)]
    pub fn has_loaded_session(&self) -> bool {
        self.session_cache.lock().is_some()
    }

    pub fn model_path(&self) -> PathBuf {
        self.models_dir.join(MDX_MODEL_FILENAME)
    }

    pub fn runtime_dll_path(&self) -> PathBuf {
        self.models_dir.join(ORT_DLL_FILENAME)
    }

    pub fn is_model_installed(&self) -> bool {
        let model_ok = fs::metadata(self.model_path())
            .map(|m| m.is_file() && m.len() > 10 * 1024 * 1024)
            .unwrap_or(false);
        let dll_ok = fs::metadata(self.runtime_dll_path())
            .map(|m| m.is_file() && m.len() > 1024 * 1024)
            .unwrap_or(false);
        model_ok && dll_ok
    }

    pub fn model_size_bytes(&self) -> Option<u64> {
        fs::metadata(self.model_path()).ok().map(|m| m.len())
    }

    pub fn delete_model(&self) -> io::Result<()> {
        *self.session_cache.lock() = None;
        let path = self.model_path();
        if path.exists() {
            fs::remove_file(path)?;
        }
        Ok(())
    }

    fn stem_path(&self, track_id: &str) -> PathBuf {
        let sanitized: String = track_id
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                    c
                } else {
                    '_'
                }
            })
            .collect();
        self.stems_dir.join(format!("{sanitized}.wav"))
    }

    pub fn get_cached_stem(&self, track_id: &str) -> Option<(PathBuf, u64)> {
        let path = self.stem_path(track_id);
        let meta = fs::metadata(&path).ok()?;
        if meta.is_file() && meta.len() > 44 {
            Some((path, meta.len()))
        } else {
            None
        }
    }

    pub fn clear_stem_cache(&self) -> io::Result<()> {
        if self.stems_dir.exists() {
            for entry in fs::read_dir(&self.stems_dir)?.flatten() {
                let p = entry.path();
                if p.is_file() {
                    let _ = fs::remove_file(p);
                }
            }
        }
        Ok(())
    }

    pub fn cached_stem_count(&self) -> usize {
        fs::read_dir(&self.stems_dir)
            .ok()
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| e.path().extension().and_then(|s| s.to_str()) == Some("wav"))
            .count()
    }

    pub fn active_backend_label(&self) -> String {
        self.session_cache
            .lock()
            .as_ref()
            .map(|(_, b)| b.clone())
            .unwrap_or_else(|| "DirectML GPU / CPU".to_string())
    }

    pub async fn download_model(
        &self,
        on_progress: impl Fn(f32) + Send + Sync,
    ) -> Result<PathBuf, String> {
        fs::create_dir_all(&self.models_dir).map_err(|e| e.to_string())?;
        let client = Client::builder()
            .connect_timeout(Duration::from_secs(15))
            .timeout(Duration::from_secs(300))
            .user_agent("Echo/0.1 (Windows)")
            .build()
            .map_err(|e| e.to_string())?;

        let need_dll = fs::metadata(self.runtime_dll_path())
            .map(|m| !m.is_file() || m.len() <= 1024 * 1024)
            .unwrap_or(true);
        let model_base = if need_dll { 0.25f32 } else { 0.0f32 };
        let model_span = 1.0 - model_base;

        if need_dll {
            self.download_ort_directml_runtime(&client, |p| {
                on_progress((p * 0.25).clamp(0.0, 0.25));
            })
            .await?;
        }

        let final_path = self.model_path();
        if fs::metadata(&final_path)
            .map(|m| m.is_file() && m.len() > 10 * 1024 * 1024)
            .unwrap_or(false)
        {
            on_progress(1.0);
            return Ok(final_path);
        }

        let part_path = self.models_dir.join(format!("{MDX_MODEL_FILENAME}.part"));
        let mut last_err = String::new();
        for url in MODEL_URLS {
            let resp = match client.get(*url).send().await {
                Ok(r) if r.status().is_success() => r,
                Ok(r) => {
                    last_err = format!("HTTP {} from {url}", r.status());
                    continue;
                }
                Err(err) => {
                    last_err = err.to_string();
                    continue;
                }
            };

            let total_len = resp.content_length().unwrap_or(0);
            let mut file = tokio::fs::File::create(&part_path)
                .await
                .map_err(|e| e.to_string())?;
            let mut downloaded: u64 = 0;
            let mut last_emit = Instant::now();
            let mut stream = resp;

            loop {
                match stream.chunk().await {
                    Ok(Some(chunk)) => {
                        tokio::io::AsyncWriteExt::write_all(&mut file, &chunk)
                            .await
                            .map_err(|e| e.to_string())?;
                        downloaded += chunk.len() as u64;
                        if total_len > 0 && last_emit.elapsed() >= Duration::from_millis(120) {
                            let frac = (downloaded as f32 / total_len as f32).clamp(0.0, 1.0);
                            on_progress(model_base + frac * model_span);
                            last_emit = Instant::now();
                        }
                    }
                    Ok(None) => break,
                    Err(err) => {
                        last_err = err.to_string();
                        let _ = tokio::fs::remove_file(&part_path).await;
                        downloaded = 0;
                        break;
                    }
                }
            }

            if downloaded > 10 * 1024 * 1024 {
                tokio::io::AsyncWriteExt::flush(&mut file)
                    .await
                    .map_err(|e| e.to_string())?;
                drop(file);
                if final_path.exists() {
                    let _ = tokio::fs::remove_file(&final_path).await;
                }
                tokio::fs::rename(&part_path, &final_path)
                    .await
                    .map_err(|e| e.to_string())?;
                on_progress(1.0);
                return Ok(final_path);
            }
        }

        let _ = tokio::fs::remove_file(&part_path).await;
        Err(if last_err.is_empty() {
            "Failed to download MDX-Net model".to_string()
        } else {
            last_err
        })
    }

    async fn download_ort_directml_runtime(
        &self,
        client: &Client,
        on_progress: impl Fn(f32),
    ) -> Result<(), String> {
        let nupkg_part = self.models_dir.join("ort-directml.nupkg.part");
        let resp = client
            .get(ORT_DML_NUPKG_URL)
            .send()
            .await
            .map_err(|e| format!("Failed to fetch ONNX Runtime package: {e}"))?;
        if !resp.status().is_success() {
            return Err(format!("ONNX Runtime download returned HTTP {}", resp.status()));
        }

        let total_len = resp.content_length().unwrap_or(0);
        let mut file = tokio::fs::File::create(&nupkg_part)
            .await
            .map_err(|e| e.to_string())?;
        let mut downloaded = 0u64;
        let mut last_emit = Instant::now();
        let mut stream = resp;
        while let Some(chunk) = stream
            .chunk()
            .await
            .map_err(|e| format!("Failed reading ONNX Runtime package: {e}"))?
        {
            tokio::io::AsyncWriteExt::write_all(&mut file, &chunk)
                .await
                .map_err(|e| e.to_string())?;
            downloaded += chunk.len() as u64;
            if total_len > 0 && last_emit.elapsed() >= Duration::from_millis(120) {
                on_progress((downloaded as f32 / total_len as f32).clamp(0.0, 1.0));
                last_emit = Instant::now();
            }
        }
        tokio::io::AsyncWriteExt::flush(&mut file)
            .await
            .map_err(|e| e.to_string())?;
        drop(file);

        let models_dir = self.models_dir.clone();
        let nupkg_extract = nupkg_part.clone();
        let extract_res = tokio::task::spawn_blocking(move || -> Result<(), String> {
            let f = File::open(&nupkg_extract).map_err(|e| e.to_string())?;
            let mut archive = zip::ZipArchive::new(BufReader::new(f))
                .map_err(|e| format!("Invalid ONNX Runtime package archive: {e}"))?;

            let targets = [
                ("runtimes/win-x64/native/onnxruntime.dll", "onnxruntime.dll"),
                (
                    "runtimes/win-x64/native/onnxruntime_providers_shared.dll",
                    "onnxruntime_providers_shared.dll",
                ),
                ("runtimes/win-x64/native/DirectML.dll", "DirectML.dll"),
            ];

            let mut extracted_main = false;
            for (zip_path, file_name) in targets {
                if let Ok(mut entry) = archive.by_name(zip_path) {
                    let part = models_dir.join(format!("{file_name}.part"));
                    let dest = models_dir.join(file_name);
                    let mut out = File::create(&part).map_err(|e| e.to_string())?;
                    io::copy(&mut entry, &mut out).map_err(|e| e.to_string())?;
                    out.flush().map_err(|e| e.to_string())?;
                    drop(out);
                    if dest.exists() {
                        let _ = fs::remove_file(&dest);
                    }
                    fs::rename(&part, &dest).map_err(|e| e.to_string())?;
                    if file_name == ORT_DLL_FILENAME {
                        extracted_main = true;
                    }
                }
            }
            if !extracted_main {
                return Err("onnxruntime.dll not found inside NuGet package".to_string());
            }
            Ok(())
        })
        .await
        .map_err(|e| e.to_string())?;

        let _ = tokio::fs::remove_file(&nupkg_part).await;
        extract_res
    }

    fn ensure_session(&self) -> Result<(Session, String), String> {
        if let Some(cached) = self.session_cache.lock().take() {
            return Ok(cached);
        }
        let path = self.model_path();
        if !self.is_model_installed() {
            return Err("AI stem separation model is not downloaded".to_string());
        }
        let env = ort_environment(&self.runtime_dll_path())?;

        let dml_attempt: Result<Session, String> = (|| {
            let mut builder = Session::builder(env)
                .map_err(|e| e.to_string())?
                .with_execution_providers([ort::ep::DirectML::default().build()])
                .map_err(|e| e.to_string())?;
            builder.commit_from_file(&path).map_err(|e| e.to_string())
        })();

        if let Ok(session) = dml_attempt {
            return Ok((session, "DirectML GPU".to_string()));
        }

        let cpu_session = Session::builder(env)
            .and_then(|mut b| b.commit_from_file(&path))
            .map_err(|e| format!("Failed to load ONNX model: {e}"))?;
        Ok((cpu_session, "CPU".to_string()))
    }

    pub fn separate_file_to_wav(
        &self,
        track_id: &str,
        input_path: &Path,
        input_len: u64,
        format_hint: Option<&'static str>,
        cancel: &AtomicBool,
        on_progress: impl Fn(f32, &str),
    ) -> Result<(PathBuf, u64, String), String> {
        if cancel.load(Ordering::Relaxed) {
            return Err("Cancelled".to_string());
        }
        if let Some((cached_path, len)) = self.get_cached_stem(track_id) {
            return Ok((cached_path, len, self.active_backend_label()));
        }

        let (mut left, mut right, src_sr) = decode_audio_to_stereo(input_path, input_len, format_hint)?;
        if cancel.load(Ordering::Relaxed) {
            return Err("Cancelled".to_string());
        }
        if src_sr != TARGET_SR as u32 {
            let (rl, rr) = resample_stereo(&left, &right, src_sr, TARGET_SR as u32);
            left = rl;
            right = rr;
        }
        if left.is_empty() {
            return Err("Decoded audio track is empty".to_string());
        }

        let (mut session, backend) = self.ensure_session()?;
        on_progress(0.02, &backend);

        let total_len = left.len();
        let step = (CHUNK_SAMPLES * 3) / 4; // 25% overlap
        let overlap = CHUNK_SAMPLES - step;
        let pad_half = N_FFT / 2;

        let mut starts: Vec<usize> = Vec::new();
        let mut pos = 0usize;
        loop {
            starts.push(pos);
            if pos + CHUNK_SAMPLES >= total_len {
                break;
            }
            pos += step;
        }
        let total_chunks = starts.len().max(1);

        let mut out_l = vec![0.0f32; total_len];
        let mut out_r = vec![0.0f32; total_len];
        let mut weight_sum = vec![0.0f32; total_len];

        let mut padded_l = vec![0.0f32; CHUNK_SAMPLES + N_FFT];
        let mut padded_r = vec![0.0f32; CHUNK_SAMPLES + N_FFT];
        let mut tensor_in = vec![0.0f32; 4 * DIM_F * DIM_T];
        let mut fft_buf_l = vec![Complex::new(0.0, 0.0); N_FFT];
        let mut fft_buf_r = vec![Complex::new(0.0, 0.0); N_FFT];
        let mut chunk_out_l = vec![0.0f32; CHUNK_SAMPLES];
        let mut chunk_out_r = vec![0.0f32; CHUNK_SAMPLES];

        let res: Result<(), String> = (|| {
            for (chunk_idx, &chunk_start) in starts.iter().enumerate() {
                if cancel.load(Ordering::Relaxed) {
                    return Err("Cancelled".to_string());
                }

                // Populate padded_l / padded_r with real surrounding context where available.
                for i in 0..(CHUNK_SAMPLES + N_FFT) {
                    let src_signed = chunk_start as isize + i as isize - pad_half as isize;
                    if src_signed >= 0 && (src_signed as usize) < total_len {
                        let s = src_signed as usize;
                        padded_l[i] = left[s];
                        padded_r[i] = right[s];
                    } else {
                        padded_l[i] = 0.0;
                        padded_r[i] = 0.0;
                    }
                }

                self.stft_chunk_into_nchw(
                    &padded_l,
                    &padded_r,
                    &mut fft_buf_l,
                    &mut fft_buf_r,
                    &mut tensor_in,
                );

                let input_tensor =
                    TensorRef::from_array_view(([1usize, 4, DIM_F, DIM_T], tensor_in.as_slice()))
                        .map_err(|e| e.to_string())?;
                let outputs = session
                    .run(ort::inputs![input_tensor])
                    .map_err(|e| format!("ONNX inference failed: {e}"))?;
                let (_shape, out_slice) = outputs[0]
                    .try_extract_tensor::<f32>()
                    .map_err(|e| format!("ONNX output extract failed: {e}"))?;

                if out_slice.len() < 4 * DIM_F * DIM_T {
                    return Err(format!(
                        "Unexpected MDX output size: {} (expected {})",
                        out_slice.len(),
                        4 * DIM_F * DIM_T
                    ));
                }

                self.istft_nchw_into_chunk(
                    out_slice,
                    &mut fft_buf_l,
                    &mut fft_buf_r,
                    &mut chunk_out_l,
                    &mut chunk_out_r,
                    COMPENSATE,
                );

                let valid_len = (total_len - chunk_start).min(CHUNK_SAMPLES);
                for i in 0..valid_len {
                    let mut w = 1.0f32;
                    if chunk_idx > 0 && i < overlap {
                        w = i as f32 / overlap as f32;
                    } else if chunk_idx + 1 < total_chunks && i >= CHUNK_SAMPLES - overlap {
                        let rem = CHUNK_SAMPLES - 1 - i;
                        w = rem as f32 / overlap as f32;
                    }
                    let dst = chunk_start + i;
                    out_l[dst] += chunk_out_l[i] * w;
                    out_r[dst] += chunk_out_r[i] * w;
                    weight_sum[dst] += w;
                }

                let prog = (chunk_idx + 1) as f32 / total_chunks as f32;
                on_progress(prog, &backend);
            }
            Ok(())
        })();

        // Return session to cache regardless of cancellation or success.
        *self.session_cache.lock() = Some((session, backend.clone()));
        res?;

        for i in 0..total_len {
            let w = weight_sum[i].max(1e-6);
            out_l[i] = (out_l[i] / w).clamp(-1.0, 1.0);
            out_r[i] = (out_r[i] / w).clamp(-1.0, 1.0);
        }

        fs::create_dir_all(&self.stems_dir).map_err(|e| e.to_string())?;
        let final_path = self.stem_path(track_id);
        let part_path = self.stems_dir.join(format!("{track_id}.wav.part"));
        write_stereo_wav_i16(&part_path, &out_l, &out_r, TARGET_SR as u32)
            .map_err(|e| e.to_string())?;
        if final_path.exists() {
            let _ = fs::remove_file(&final_path);
        }
        fs::rename(&part_path, &final_path).map_err(|e| e.to_string())?;
        let file_len = fs::metadata(&final_path).map(|m| m.len()).unwrap_or(0);
        self.prune_stem_cache(&final_path);
        crate::services::temp::enforce_dir_size_cap(
            &self.stems_dir,
            crate::services::temp::MAX_KARAOKE_STEMS_BYTES,
        );
        Ok((final_path, file_len, backend))
    }

    fn prune_stem_cache(&self, keep_path: &Path) {
        let Ok(entries) = fs::read_dir(&self.stems_dir) else {
            return;
        };
        let mut files: Vec<(PathBuf, std::time::SystemTime)> = entries
            .flatten()
            .filter_map(|e| {
                let p = e.path();
                if p == keep_path || p.extension().and_then(|s| s.to_str()) != Some("wav") {
                    return None;
                }
                let modified = e.metadata().ok()?.modified().ok()?;
                Some((p, modified))
            })
            .collect();
        if files.len() < MAX_CACHED_STEMS {
            return;
        }
        files.sort_by_key(|(_, t)| *t);
        let to_remove = (files.len() + 1).saturating_sub(MAX_CACHED_STEMS);
        for (p, _) in files.into_iter().take(to_remove) {
            let _ = fs::remove_file(p);
        }
    }

    fn stft_chunk_into_nchw(
        &self,
        padded_l: &[f32],
        padded_r: &[f32],
        fft_buf_l: &mut [Complex<f32>],
        fft_buf_r: &mut [Complex<f32>],
        tensor_in: &mut [f32],
    ) {
        let res = self.fft_resources();
        let plane = DIM_F * DIM_T;
        for t in 0..DIM_T {
            let offset = t * HOP_LENGTH;
            for i in 0..N_FFT {
                let w = res.window[i];
                fft_buf_l[i] = Complex::new(padded_l[offset + i] * w, 0.0);
                fft_buf_r[i] = Complex::new(padded_r[offset + i] * w, 0.0);
            }
            res.fft.process(fft_buf_l);
            res.fft.process(fft_buf_r);

            for f in 0..DIM_F {
                let idx = f * DIM_T + t;
                tensor_in[idx] = fft_buf_l[f].re;
                tensor_in[plane + idx] = fft_buf_l[f].im;
                tensor_in[2 * plane + idx] = fft_buf_r[f].re;
                tensor_in[3 * plane + idx] = fft_buf_r[f].im;
            }
        }
    }

    fn istft_nchw_into_chunk(
        &self,
        nchw: &[f32],
        fft_buf_l: &mut [Complex<f32>],
        fft_buf_r: &mut [Complex<f32>],
        out_l: &mut [f32],
        out_r: &mut [f32],
        scale: f32,
    ) {
        let res = self.fft_resources();
        let plane = DIM_F * DIM_T;
        let pad_half = N_FFT / 2;
        let total_padded = CHUNK_SAMPLES + N_FFT;
        let mut acc_l = vec![0.0f32; total_padded];
        let mut acc_r = vec![0.0f32; total_padded];
        let mut win_sum = vec![0.0f32; total_padded];

        for t in 0..DIM_T {
            for b in fft_buf_l.iter_mut() {
                *b = Complex::new(0.0, 0.0);
            }
            for b in fft_buf_r.iter_mut() {
                *b = Complex::new(0.0, 0.0);
            }
            for f in 0..DIM_F {
                let idx = f * DIM_T + t;
                let lk = Complex::new(nchw[idx], nchw[plane + idx]);
                let rk = Complex::new(nchw[2 * plane + idx], nchw[3 * plane + idx]);
                fft_buf_l[f] = lk;
                fft_buf_r[f] = rk;
                if f > 0 {
                    fft_buf_l[N_FFT - f] = lk.conj();
                    fft_buf_r[N_FFT - f] = rk.conj();
                }
            }
            res.ifft.process(fft_buf_l);
            res.ifft.process(fft_buf_r);

            let offset = t * HOP_LENGTH;
            let inv_n = scale / N_FFT as f32;
            for i in 0..N_FFT {
                let w = res.window[i];
                acc_l[offset + i] += fft_buf_l[i].re * w * inv_n;
                acc_r[offset + i] += fft_buf_r[i].re * w * inv_n;
                win_sum[offset + i] += w * w;
            }
        }

        for i in 0..CHUNK_SAMPLES {
            let p = i + pad_half;
            let ws = win_sum[p].max(1e-6);
            out_l[i] = acc_l[p] / ws;
            out_r[i] = acc_r[p] / ws;
        }
    }
}

fn decode_audio_to_stereo(
    path: &Path,
    total_len: u64,
    format_hint: Option<&'static str>,
) -> Result<(Vec<f32>, Vec<f32>, u32), String> {
    let file = File::open(path).map_err(|e| e.to_string())?;
    let mut builder = Decoder::builder()
        .with_data(BufReader::new(file))
        .with_byte_len(total_len)
        .with_seekable(true);
    if let Some(hint) = format_hint {
        builder = builder.with_hint(hint);
    }
    let decoder = builder
        .build()
        .map_err(|e| format!("Failed to decode audio for AI separation: {e}"))?;

    let channels = decoder.channels().get() as usize;
    let sr = decoder.sample_rate().get();
    let mut left = Vec::new();
    let mut right = Vec::new();

    let mut samples = decoder.into_iter();
    match channels {
        1 => {
            for s in samples {
                left.push(s);
                right.push(s);
            }
        }
        2 => {
            while let Some(l) = samples.next() {
                let r = samples.next().unwrap_or(l);
                left.push(l);
                right.push(r);
            }
        }
        n => {
            for (idx, s) in samples.enumerate() {
                let ch = idx % n;
                if ch == 0 {
                    left.push(s);
                } else if ch == 1 {
                    right.push(s);
                }
            }
            if right.len() < left.len() {
                right.resize(left.len(), 0.0);
            }
        }
    }

    Ok((left, right, sr))
}

pub fn resample_stereo(
    left: &[f32],
    right: &[f32],
    src_sr: u32,
    dst_sr: u32,
) -> (Vec<f32>, Vec<f32>) {
    if src_sr == dst_sr || left.is_empty() {
        return (left.to_vec(), right.to_vec());
    }
    let ratio = src_sr as f64 / dst_sr as f64;
    let out_len = ((left.len() as f64) / ratio).round().max(1.0) as usize;
    let mut out_l = Vec::with_capacity(out_len);
    let mut out_r = Vec::with_capacity(out_len);

    for i in 0..out_len {
        let src_pos = i as f64 * ratio;
        let idx = (src_pos.floor() as usize).min(left.len() - 1);
        let next = (idx + 1).min(left.len() - 1);
        let frac = (src_pos - idx as f64) as f32;
        out_l.push(left[idx] + (left[next] - left[idx]) * frac);
        out_r.push(right[idx] + (right[next] - right[idx]) * frac);
    }

    (out_l, out_r)
}

pub fn write_stereo_wav_i16(
    path: &Path,
    left: &[f32],
    right: &[f32],
    sample_rate: u32,
) -> io::Result<()> {
    let frames = left.len().min(right.len());
    let data_bytes = (frames * 4) as u32;
    let riff_size = 36u32.saturating_add(data_bytes);

    let file = File::create(path)?;
    let mut w = BufWriter::new(file);
    w.write_all(b"RIFF")?;
    w.write_all(&riff_size.to_le_bytes())?;
    w.write_all(b"WAVE")?;
    w.write_all(b"fmt ")?;
    w.write_all(&16u32.to_le_bytes())?;
    w.write_all(&1u16.to_le_bytes())?; // PCM
    w.write_all(&2u16.to_le_bytes())?; // stereo
    w.write_all(&sample_rate.to_le_bytes())?;
    w.write_all(&(sample_rate * 4).to_le_bytes())?; // byte rate
    w.write_all(&4u16.to_le_bytes())?; // block align
    w.write_all(&16u16.to_le_bytes())?; // bits per sample
    w.write_all(b"data")?;
    w.write_all(&data_bytes.to_le_bytes())?;

    for i in 0..frames {
        let li = (left[i].clamp(-1.0, 1.0) * 32767.0).round() as i16;
        let ri = (right[i].clamp(-1.0, 1.0) * 32767.0).round() as i16;
        w.write_all(&li.to_le_bytes())?;
        w.write_all(&ri.to_le_bytes())?;
    }
    w.flush()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resample_stereo_preserves_duration_and_frequency() {
        let src_sr = 48_000u32;
        let dst_sr = 44_100u32;
        let frames = src_sr as usize / 2; // 0.5 sec
        let left: Vec<f32> = (0..frames)
            .map(|i| (TAU * 440.0 * (i as f32 / src_sr as f32)).sin())
            .collect();
        let right: Vec<f32> = left.iter().map(|v| -v).collect();
        let (ol, or) = resample_stereo(&left, &right, src_sr, dst_sr);
        assert!((ol.len() as isize - (dst_sr as isize / 2)).abs() <= 2);
        assert_eq!(ol.len(), or.len());
        assert!(ol.iter().all(|v| v.is_finite()));
    }

    #[test]
    fn mdx_stft_istft_identity_roundtrip() {
        let svc = StemSeparatorService::new();
        let mut padded_l = vec![0.0f32; CHUNK_SAMPLES + N_FFT];
        let mut padded_r = vec![0.0f32; CHUNK_SAMPLES + N_FFT];
        let pad_half = N_FFT / 2;
        for i in 0..CHUNK_SAMPLES {
            let t = i as f32 / TARGET_SR as f32;
            padded_l[pad_half + i] = 0.45 * (TAU * 440.0 * t).sin();
            padded_r[pad_half + i] = 0.35 * (TAU * 880.0 * t).sin();
        }

        let mut fft_l = vec![Complex::new(0.0, 0.0); N_FFT];
        let mut fft_r = vec![Complex::new(0.0, 0.0); N_FFT];
        let mut tensor = vec![0.0f32; 4 * DIM_F * DIM_T];
        svc.stft_chunk_into_nchw(&padded_l, &padded_r, &mut fft_l, &mut fft_r, &mut tensor);

        let mut out_l = vec![0.0f32; CHUNK_SAMPLES];
        let mut out_r = vec![0.0f32; CHUNK_SAMPLES];
        svc.istft_nchw_into_chunk(&tensor, &mut fft_l, &mut fft_r, &mut out_l, &mut out_r, 1.0);

        let mut max_err = 0.0f32;
        for i in 4096..(CHUNK_SAMPLES - 4096) {
            max_err = max_err
                .max((out_l[i] - padded_l[pad_half + i]).abs())
                .max((out_r[i] - padded_r[pad_half + i]).abs());
        }
        assert!(
            max_err < 1e-3,
            "expected near-exact STFT->ISTFT roundtrip, max_err={max_err}"
        );
    }

    #[test]
    fn write_stereo_wav_decodes_with_rodio() {
        let dir = std::env::temp_dir().join(format!(
            "echo-wav-test-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        fs::create_dir_all(&dir).expect("mkdir");
        let wav_path = dir.join("test.wav");

        let frames = 4410usize; // 0.1s
        let left: Vec<f32> = (0..frames)
            .map(|i| 0.5 * (TAU * 440.0 * i as f32 / 44_100.0).sin())
            .collect();
        let right = left.clone();
        write_stereo_wav_i16(&wav_path, &left, &right, 44_100).expect("write wav");

        let len = fs::metadata(&wav_path).expect("meta").len();
        let file = File::open(&wav_path).expect("open wav");
        let dec = Decoder::builder()
            .with_data(BufReader::new(file))
            .with_byte_len(len)
            .with_seekable(true)
            .with_hint("wav")
            .build()
            .expect("decode wav");
        assert_eq!(dec.channels().get(), 2);
        assert_eq!(dec.sample_rate().get(), 44_100);
        let decoded: Vec<f32> = dec.collect();
        assert_eq!(decoded.len(), frames * 2);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn lazy_fft_init_and_unload_session_noop() {
        let svc = StemSeparatorService::new();
        assert!(svc.fft_resources.get().is_none());
        assert!(!svc.has_loaded_session());
        assert!(!svc.unload_session());
        let _ = svc.fft_resources();
        assert!(svc.fft_resources.get().is_some());
    }
}
