//! 三个引擎（整段 SenseVoice / 流式 Zipformer / 标点 CT-Transformer）的
//! 构造与加载，加上 AppState 和界面要的 Status。
//!
//! 「模型长什么样」在这里，「拿着模型怎么识别」在 asr.rs。

use std::collections::HashSet;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use serde::Serialize;
use sherpa_onnx::{
    OfflinePunctuation, OfflinePunctuationConfig, OfflinePunctuationModelConfig, OfflineRecognizer,
    OfflineRecognizerConfig, OfflineSenseVoiceModelConfig, SileroVadModelConfig, VadModelConfig,
    VoiceActivityDetector,
};
use tauri::{AppHandle, Emitter};

use crate::asr::{
    clean, should_pre_roll, MergedSegment, Segment, SegmentMerger, Transcript, PRE_ROLL_SAMPLES,
    SAMPLE_RATE, VAD_WINDOW,
};
use crate::error_code::{code, code_detail, ErrorCode};
use crate::log::{self, on_off};
use crate::models;
use crate::models::ModelPaths;
use crate::settings::{self, Settings};
pub struct AppState {
    /// 设置的锁外面包一层 `Arc`：加载引擎的阻塞线程要在**持有引擎锁**的前提下
    /// 读设置（见 `install_engine`），得能把它带进那个线程。
    pub settings: Arc<Mutex<Settings>>,
    /// 正在进行的录音（采集器 + 识别会话的停止信号 + 模式）。
    ///
    /// **一个槽**：采集器与它的识别会话必须同行（只持有其一，识别线程永远
    /// 收不到 stop → 线程泄漏、麦克风不关、语言/ITN 永久锁死）。
    /// 装进一个值里，这个配对由类型保证 —— 早先是四个槽（采集器 + 三个会话
    /// 槽），三个会话槽类型完全相同，写错编译不报错、也没测试盯。
    pub session: Mutex<Option<crate::record::Session>>,
    pub recording_starting: AtomicBool,
    pub next_recording_id: std::sync::atomic::AtomicU64,
    pub engine: Arc<Mutex<Option<Arc<Engine>>>>,
    pub streaming_engine: Arc<Mutex<Option<Arc<StreamingEngine>>>>,
    pub punct_engine: Arc<Mutex<Option<Arc<PunctuationEngine>>>>,
    pub cancel_download: Arc<AtomicBool>,
    pub downloading: Arc<AtomicBool>,
    /// 流式模型下载有自己的一套标志：整段在下载时不该把流式也挡住
    /// （两个下载可以同时跑，进度靠事件载荷里的 kind 区分）。
    pub cancel_download_streaming: Arc<AtomicBool>,
    pub downloading_streaming: Arc<AtomicBool>,
}

pub struct RecordingStartGuard<'a>(&'a AtomicBool);

pub struct DownloadFlagGuard(Arc<AtomicBool>);

impl Drop for RecordingStartGuard<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

impl DownloadFlagGuard {
    pub fn new(flag: Arc<AtomicBool>) -> Self {
        Self(flag)
    }
}

impl Drop for DownloadFlagGuard {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

impl AppState {
    /// 先占启动标志，再查会话槽；登记完成或提前返回时由 Drop 释放。
    pub fn begin_recording(&self) -> Result<RecordingStartGuard<'_>, String> {
        if self.recording_starting.swap(true, Ordering::SeqCst) {
            return Err(code(ErrorCode::RecordAlreadyRecording));
        }
        let guard = RecordingStartGuard(&self.recording_starting);
        if self
            .session
            .lock()
            .map_err(|_| code(ErrorCode::ErrorRecordState))?
            .is_some()
        {
            return Err(code(ErrorCode::RecordAlreadyRecording));
        }
        Ok(guard)
    }

    pub fn new(settings: Settings) -> Self {
        Self {
            settings: Arc::new(Mutex::new(settings)),
            session: Mutex::new(None),
            recording_starting: AtomicBool::new(false),
            next_recording_id: std::sync::atomic::AtomicU64::new(1),
            engine: Arc::new(Mutex::new(None)),
            streaming_engine: Arc::new(Mutex::new(None)),
            punct_engine: Arc::new(Mutex::new(None)),
            cancel_download: Arc::new(AtomicBool::new(false)),
            downloading: Arc::new(AtomicBool::new(false)),
            cancel_download_streaming: Arc::new(AtomicBool::new(false)),
            downloading_streaming: Arc::new(AtomicBool::new(false)),
        }
    }

    pub fn settings(&self) -> Settings {
        self.settings.lock().map(|s| s.clone()).unwrap_or_default()
    }
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EngineState {
    phase: &'static str,
    pub message: Option<String>,
}
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    pub model_ready: bool,
    pub model_source: Option<String>,
    pub model_dir: Option<String>,
    pub model_dir_custom: bool,
    pub vad_ready: bool,
    pub output_dir: String,
    pub language: String,
    pub mode: String,
    pub itn: bool,
    /// 整段模型正在下载
    pub downloading: bool,
    /// 流式模型正在下载（两个下载各用各的标志，可以同时跑）
    pub downloading_streaming: bool,
    pub installed_bytes: u64,
    pub total_bytes: u64,
    pub streaming_ready: bool,
    pub streaming_dir: Option<String>,
    pub streaming_bytes: u64,
    pub streaming_total_bytes: u64,
    pub punct: bool,
    pub punct_ready: bool,
    pub hotwords: Vec<String>,
    /// 术语表里模型不认识的条目数（模型没下载时算不出来，按 0 记）
    pub hotwords_ignored: usize,
    /// 云端 provider 在**协议层**丢掉的术语条数（各家限制不同：长度、条数、字符）。
    ///
    /// 与 `hotwords_ignored` 分开：一个是「模型词表不认识」，一个是「协议不收」。
    pub cloud_hotwords_ignored: usize,
    pub input_device: Option<String>,
    pub punct_bytes: u64,
    pub punct_total_bytes: u64,
    pub app_version: String,
    /// 云端是否已配置（活动连接的 API key 非空即 true）。只回传布尔值，key 本身不进状态。
    pub cloud_configured: bool,
    /// 活动连接的服务地址（空 = 用 provider 默认端点）。不是凭据，可以回传。
    pub cloud_base_url: String,
    /// 活动连接的 provider 标识（不是凭据，可以回传）。
    pub cloud_provider: String,
    /// 当前 provider 是否支持请求级术语表（界面据此提示限制）。
    pub cloud_supports_keywords: bool,
    /// 活动连接的资源标识（火山的 `X-Api-Resource-Id`；空 = 用默认）。不是凭据。
    pub cloud_resource_id: String,
    /// 活动连接的模型名（空 = 用 provider 默认模型）。不是凭据，可以回传。
    pub cloud_model: String,
    /// 云端连接列表（每条一整套配置）。**凭据只回传掩码**，明文不回传。
    pub cloud_profiles: Vec<CloudProfileView>,
    /// 正在使用的那条连接的 id（空 = 没配过云端）。
    pub cloud_active_profile: String,
}

/// 一条云端连接的回传形态。
///
/// **凭据只有掩码**（`sk-c…HePU`）—— 明文留在 settings 里，不回传前端
/// （RC-K6 守着这条）。这里单独定一个回传类型，就是为了让明文**没有机会**
/// 被序列化出去。
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CloudProfileView {
    pub id: String,
    /// 用户自己起的名字（列表里显示）。
    pub label: String,
    /// provider（`realtime` / `volcengine` / `aliyun`）。
    pub provider: String,
    /// 服务地址（空 = 用该 provider 的默认端点）。
    pub base_url: String,
    /// 模型 / 资源标识 —— **按 provider 解释**（火山的这里是资源标识）。
    pub model: String,
    /// 掩码后的凭据（头 4 + 尾 4；没有凭据则空串）。
    pub key_mask: String,
}

/// 云端是否已配置：API key 非空即认为已配置。
///
/// 抽成纯函数是为了能脱开 `AppHandle` 单测，同时把「key 非空 → true」这条
/// 判定固定下来 —— 状态里只许有布尔值，key 明文绝不能出现在 Status 序列化里。
fn cloud_configured(settings: &Settings) -> bool {
    settings
        .active_cloud_profile()
        .map(|profile| !profile.api_key.trim().is_empty())
        .unwrap_or(false)
}

/// 连接列表的回传形态（凭据只回掩码）。
fn cloud_profile_views(settings: &Settings) -> Vec<CloudProfileView> {
    settings
        .cloud_profiles
        .iter()
        .map(|profile| CloudProfileView {
            id: profile.id.clone(),
            label: profile.label.clone(),
            provider: profile.provider.clone(),
            base_url: profile.base_url.clone(),
            model: profile.model.clone(),
            key_mask: crate::settings::mask_secret(&profile.api_key),
        })
        .collect()
}

pub fn output_dir(app: &AppHandle, settings: &Settings) -> PathBuf {
    settings
        .output_dir
        .as_ref()
        .map(PathBuf::from)
        .unwrap_or_else(|| settings::default_output_dir(app))
}

pub fn status_of(app: &AppHandle, state: &AppState) -> Status {
    let settings = state.settings();
    let paths = models::resolve(app, settings.model_dir.as_deref());
    let installed_bytes = models::install_dir(app)
        .ok()
        .map(|dir| {
            models::ASSETS
                .iter()
                .filter_map(|asset| fs::metadata(dir.join(asset.name)).ok())
                .map(|meta| meta.len())
                .sum()
        })
        .unwrap_or(0);
    let total_bytes: u64 = models::ASSETS.iter().map(|a| a.bytes).sum();
    let streaming = models::resolve_streaming(app);
    let streaming_bytes = models::streaming_install_dir(app)
        .ok()
        .map(|dir| {
            models::STREAM_ASSETS
                .iter()
                .filter_map(|asset| fs::metadata(dir.join(asset.name)).ok())
                .map(|meta| meta.len())
                .sum()
        })
        .unwrap_or(0);
    // 模型词表外的字：这些术语流式用不了（sherpa 会整条跳过）。
    let hotwords_ignored = streaming
        .as_ref()
        .map(|paths| {
            let vocab = streaming_vocab_chars(&paths.tokens);
            split_hotwords_by_vocab(&settings.hotwords, &vocab).1.len()
        })
        .unwrap_or(0);
    // 云端 provider 的协议层丢弃：各家限制不同（阿里的 15 字规范、火山的 100 条
    // 上限、Realtime 的字符限制）—— 用户得知道哪些术语没送出去。
    let cloud_hotwords_ignored = crate::asr::cloud::cloud_hotwords_ignored(&settings);
    Status {
        model_ready: paths.is_some(),
        vad_ready: paths.as_ref().map(|p| p.vad.is_some()).unwrap_or(false),
        model_source: paths.as_ref().map(|p| p.source.clone()),
        model_dir: paths.as_ref().map(|p| p.dir.clone()),
        model_dir_custom: settings.model_dir.is_some(),
        output_dir: output_dir(app, &settings).to_string_lossy().into_owned(),
        language: settings.language.clone(),
        mode: settings.mode.clone(),
        itn: settings.itn,
        // 两个下载各用各的标志：整段在下载时不该把流式也标成忙。
        downloading: state.downloading.load(Ordering::Relaxed),
        downloading_streaming: state.downloading_streaming.load(Ordering::Relaxed),
        installed_bytes,
        total_bytes,
        streaming_ready: streaming.is_some(),
        streaming_dir: streaming.map(|p| p.dir),
        streaming_bytes,
        // 流式下载 = 流式模型 + 标点模型
        streaming_total_bytes: models::streaming_total_bytes() + models::PUNCT.bytes,
        punct: settings.punct,
        punct_ready: models::resolve_punctuation(app).is_some(),
        hotwords: settings.hotwords.clone(),
        hotwords_ignored,
        cloud_hotwords_ignored,
        input_device: settings.input_device.clone(),
        punct_bytes: models::punctuation_install_dir(app)
            .ok()
            .and_then(|dir| fs::metadata(dir.join(models::PUNCT.name)).ok())
            .map(|meta| meta.len())
            .unwrap_or(0),
        punct_total_bytes: models::PUNCT.bytes,
        app_version: app.package_info().version.to_string(),
        cloud_configured: cloud_configured(&settings),
        // 下面几个字段都取**活动连接**（正在使用的那条）。
        cloud_base_url: settings
            .active_cloud_profile()
            .map(|profile| profile.base_url.clone())
            .unwrap_or_default(),
        cloud_provider: settings
            .active_cloud_profile()
            .map(|profile| profile.provider.clone())
            .unwrap_or_default(),
        cloud_supports_keywords: settings
            .active_cloud_profile()
            .and_then(|profile| crate::asr::cloud::provider_capabilities(&profile.provider))
            .map(|caps| caps.supports_keywords)
            .unwrap_or(false),
        cloud_model: settings
            .active_cloud_profile()
            .map(|profile| profile.model.clone())
            .unwrap_or_default(),
        // 火山那一列是资源标识；两家模型名不同 → 界面按 provider 解释这个字段。
        cloud_resource_id: settings
            .active_cloud_profile()
            .filter(|profile| profile.provider == "volcengine")
            .map(|profile| profile.model.clone())
            .unwrap_or_default(),
        cloud_profiles: cloud_profile_views(&settings),
        cloud_active_profile: settings.cloud_active_profile.clone(),
    }
}

pub fn persist(app: &AppHandle, state: &AppState) -> Result<(), String> {
    let settings = settings_for_persist(state)?;
    settings::save(app, &settings)
}

/// 落盘前取设置：锁中毒时**不能**退回默认值 —— 读路径 `settings()` 的
/// `unwrap_or_default` 一旦写进 `settings.json`，云端连接 / 凭据 / 热词 /
/// 模型目录会一次性全丢。
fn settings_for_persist(state: &AppState) -> Result<Settings, String> {
    state
        .settings
        .lock()
        .map(|settings| settings.clone())
        .map_err(|_| code(ErrorCode::ErrorSettingsState))
}

/// 把加载结果映射成引擎状态事件：成功 ready，失败 error。
///
/// 抽成纯函数是为了能脱开 `AppHandle` 单测 —— 少了 error 事件，
/// 前端徽标会永远停在「加载中」。
fn engine_state_for<T>(outcome: &Result<T, String>) -> EngineState {
    match outcome {
        Ok(_) => EngineState {
            phase: "ready",
            message: None,
        },
        Err(err) => EngineState {
            phase: "error",
            message: Some(err.clone()),
        },
    }
}

/// 整段引擎的身份：它是照着哪些设置建的。
///
/// 引擎照着**当时的**设置构建。设置变了（模型目录 / 语言 / ITN），
/// 旧引擎就过期了 —— 继续用它 = 把新设置静默吞掉。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OfflineEngineKey {
    /// 实际用的模型目录（解析后的真实路径，不是设置里那个原始字符串）
    pub model_dir: String,
    pub language: String,
    pub itn: bool,
}

/// 流式引擎的身份：照着哪份热词表建的。
///
/// 词表是建解码器时定死的（greedy vs modified_beam_search），
/// 换了词表不重建 = 新术语表不生效。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StreamingEngineKey {
    pub hotwords: Vec<String>,
}

/// 装引擎时需要的设置快照：只含影响识别的字段。
///
/// **不要整体 clone `Settings`**：那会把云端连接的 `api_key` 明文一起带进来
/// （凭据扩散面）。新增影响引擎身份的设置时，在这里同步加字段。
#[derive(Clone, Debug, Default)]
pub struct EngineSettings {
    pub model_dir: Option<String>,
    pub language: String,
    pub itn: bool,
    pub hotwords: Vec<String>,
}

impl From<&Settings> for EngineSettings {
    fn from(settings: &Settings) -> Self {
        Self {
            model_dir: settings.model_dir.clone(),
            language: settings.language.clone(),
            itn: settings.itn,
            hotwords: settings.hotwords.clone(),
        }
    }
}

/// 装引擎的骨架：拿槽锁 → 锁内读设置 → 算这次要装的身份 → 比身份 → 复用或重建。
///
/// 「锁内读设置」是关键：设置是在**锁外**被改的（`set_model_dir` /
/// `set_hotwords`），读设置和装引擎之间只要有缝，旧快照就会把新设置顶掉；
/// 而原来的陈旧判定只看语言和 ITN，还不自愈 —— 新设置被静默吞掉。
///
/// 身份必须覆盖**所有**影响识别的设置：整段是模型目录 / 语言 / ITN，
/// 流式是热词。只比语言和 ITN 的话，换了模型目录照样复用旧引擎。
pub fn install_engine<T, K, P>(
    engine_slot: &Mutex<Option<Arc<T>>>,
    settings: &Mutex<Settings>,
    key_of: impl Fn(&T) -> K,
    prepare: impl Fn(&EngineSettings) -> Result<(K, P), String>,
    build: impl FnOnce(P) -> Result<T, String>,
    lock_error: ErrorCode,
) -> Result<Arc<T>, String>
where
    K: PartialEq,
{
    let mut guard = engine_slot.lock().map_err(|_| code(lock_error))?;
    // ★ 锁内读设置：设置在锁外被改，这里读到的就是改完之后的那份。
    // 只取引擎身份需要的字段，不整体 clone `Settings`（凭据不进来）；
    // 设置锁中毒就报错，不退回默认设置去建引擎。
    let current = settings
        .lock()
        .map(|s| EngineSettings::from(&*s))
        .map_err(|_| code(ErrorCode::ErrorSettingsState))?;
    let (wanted, prepared) = prepare(&current)?;
    if let Some(existing) = guard.as_ref() {
        if key_of(existing) == wanted {
            return Ok(existing.clone());
        }
    }
    let built = Arc::new(build(prepared)?);
    *guard = Some(built.clone());
    Ok(built)
}

/// 加载（必要时重建）整段引擎，返回可用的引擎句柄。
///
/// 返回句柄而不是让调用方再去取一次：二次取锁既会在 async 执行器上
/// 阻塞（模型加载时那把锁能被占住好几秒），也会出现「load 与取之间
/// 引擎被换掉」的缝。
pub async fn load_engine(app: &AppHandle, state: &AppState) -> Result<Arc<Engine>, String> {
    let handle = app.clone();
    let _ = handle.emit(
        "engine:state",
        EngineState {
            phase: "loading",
            message: None,
        },
    );
    let slot = state.engine.clone();
    let settings = state.settings.clone();
    let build_app = handle.clone();
    let outcome = tauri::async_runtime::spawn_blocking(move || -> Result<Arc<Engine>, String> {
        install_engine(
            &slot,
            &settings,
            |engine: &Engine| engine.key.clone(),
            |s: &EngineSettings| {
                let paths = models::resolve(&build_app, s.model_dir.as_deref())
                    .ok_or_else(|| code(ErrorCode::ModelNeedOffline))?;
                let key = OfflineEngineKey {
                    model_dir: paths.dir.clone(),
                    language: s.language.clone(),
                    itn: s.itn,
                };
                Ok((key.clone(), (paths, key)))
            },
            |(paths, key): (ModelPaths, OfflineEngineKey)| {
                let loaded = Engine::new(&paths, &key.language, key.itn)?;
                log::info(format!(
                    "离线引擎加载完成：语言 {}，ITN {}，模型 {}",
                    key.language,
                    on_off(key.itn),
                    paths.dir
                ));
                Ok(loaded)
            },
            ErrorCode::ErrorEngineState,
        )
    })
    .await
    .map_err(|e| code_detail(ErrorCode::ModelLoadFailed, e))?;

    let _ = handle.emit("engine:state", engine_state_for(&outcome));
    outcome
}

/// 快路径：缓存里已经有引擎就直接拿。
///
/// 用 `try_lock` 而不是 `lock`：锁被占着说明**别的线程正在加载模型**
/// （239 MB / 161 MB / 294 MB，要好几秒）。在 async 执行器线程上死等
/// 会把整个执行器卡住 —— 命令的响应被拖到模型加载完，用户看着像界面冻住。
/// 拿不到就往下走加载路径：它在阻塞线程上等，而且拿到锁后会重新检查
/// 一遍，不会重复加载同一份模型。
pub fn cached_engine<T>(slot: &Mutex<Option<Arc<T>>>) -> Option<Arc<T>> {
    slot.try_lock().ok().and_then(|guard| guard.clone())
}

/// 快路径：缓存里的流式引擎身份与当前设置对得上就直接拿。
///
/// 对不上（刚改过热词）就不能拿 —— 拿了就等于把新设置静默吞掉。
///
/// 用 `try_lock` 而不是 `lock`：锁被占着说明**别的线程正在加载模型**
/// （239 MB / 161 MB / 294 MB，要好几秒）。在 async 执行器线程上死等
/// 会把整个执行器卡住 —— 命令的响应被拖到模型加载完，用户看着像界面冻住。
/// 拿不到就往下走加载路径：它在阻塞线程上等，而且拿到锁后会重新检查
/// 一遍，不会重复加载同一份模型。
pub fn cached_streaming_engine(
    engine_slot: &Mutex<Option<Arc<StreamingEngine>>>,
    settings: &Mutex<Settings>,
) -> Option<Arc<StreamingEngine>> {
    let guard = engine_slot.try_lock().ok()?;
    let engine = guard.as_ref()?.clone();
    let current = settings
        .lock()
        .map(|s| s.hotwords.clone())
        .unwrap_or_default();
    if engine.key.hotwords == current {
        Some(engine)
    } else {
        None
    }
}

pub async fn ensure_streaming_engine(
    app: &AppHandle,
    state: &AppState,
) -> Result<Arc<StreamingEngine>, String> {
    if let Some(engine) = cached_streaming_engine(&state.streaming_engine, &state.settings) {
        return Ok(engine);
    }
    let _ = app.emit(
        "streaming:state",
        EngineState {
            phase: "loading",
            message: None,
        },
    );
    let slot = state.streaming_engine.clone();
    let settings = state.settings.clone();
    let build_app = app.clone();
    // 检查和加载放在同一把锁里：预热和点录音并发时只会加载一份 161 MB 模型。
    let outcome = match tauri::async_runtime::spawn_blocking(
        move || -> Result<Arc<StreamingEngine>, String> {
            install_engine(
                &slot,
                &settings,
                |engine: &StreamingEngine| engine.key.clone(),
                |s: &EngineSettings| {
                    let key = StreamingEngineKey {
                        hotwords: s.hotwords.clone(),
                    };
                    Ok((key.clone(), key))
                },
                |key: StreamingEngineKey| {
                    let paths = models::resolve_streaming(&build_app)
                        .ok_or_else(|| code(ErrorCode::ModelNeedStreaming))?;
                    let engine = StreamingEngine::new(&paths, &key.hotwords)?;
                    log::info(format!(
                        "流式引擎加载完成：热词 {} 条，模型 {}",
                        key.hotwords.len(),
                        paths.dir
                    ));
                    Ok(engine)
                },
                ErrorCode::ErrorStreamEngineState,
            )
        },
    )
    .await
    {
        Ok(inner) => inner,
        Err(e) => Err(code_detail(ErrorCode::ModelStreamLoadFailed, e)),
    };

    // 成功发 ready，失败发 error —— 和整段侧 load_engine 一个范式。
    // 少了 error 事件，前端 state.engine 会永远停在 loading（徽标卡「加载中」）。
    let _ = app.emit("streaming:state", engine_state_for(&outcome));
    outcome
}

pub async fn ensure_punctuation(
    app: &AppHandle,
    state: &AppState,
) -> Result<Arc<PunctuationEngine>, String> {
    if let Some(engine) = cached_engine(&state.punct_engine) {
        return Ok(engine);
    }
    let model =
        models::resolve_punctuation(app).ok_or_else(|| code(ErrorCode::ModelPunctNotReady))?;
    // 同上：检查和加载在同一把锁里，避免并发加载两份 294 MB 标点模型。
    let engine_slot = state.punct_engine.clone();
    let engine =
        tauri::async_runtime::spawn_blocking(move || -> Result<Arc<PunctuationEngine>, String> {
            let mut guard = engine_slot
                .lock()
                .map_err(|_| code(ErrorCode::ErrorPunctEngineState))?;
            if let Some(engine) = guard.as_ref() {
                return Ok(engine.clone());
            }
            let engine = Arc::new(PunctuationEngine::new(&model)?);
            log::info(format!("标点引擎加载完成：模型 {model}"));
            *guard = Some(engine.clone());
            Ok(engine)
        })
        .await
        .map_err(|e| code_detail(ErrorCode::ModelPunctLoadFailed, e))??;
    Ok(engine)
}

// ──────────────────── 引擎构造 ────────────────────

/// VAD 认为「一句话太长」的阈值：sherpa 的 max_speech_duration 不是硬切，
/// 是「把 VAD 参数调严」（min_silence 0.5→0.1、threshold 0.5→0.9 逼它找静音），
/// 连续说话时找不到，句子可以长到 1 分钟以上。给 32 秒会触发 CircularBuffer 扩容。
const MAX_SEGMENT_SECONDS: f32 = 30.0;

/// VAD 的静音阈值：句间要静音多久才算断句（秒）。
///
/// 0.5 秒比 Silero 官方默认（0.1 秒）保守 5 倍，句子拖得长、尾巴带静音。
/// 调到 0.3 治「拖带静音」。**整段和流式必须一致** —— 否则两种模式的断句行为
/// 不一样，同一段音频在两个模式里会切出不同数量的句子。
const VAD_MIN_SILENCE: f32 = 0.3;

/// VAD 的语音判定阈值（Silero 输出「这是语音」的概率下限）。
///
/// 0.5 是 Silero 官方默认，按**近场、干净人声**标定。手机外放 + BGM 是远场 +
/// 混响 + 音乐叠加，语音概率长期在 0.2–0.4 之间抖：threshold 0.5 会把整段
/// 人声判成非语音丢掉。2026-11-28 真实采集（120s，手机外放短视频）实测：
///
/// | threshold | VAD 判成语音 | 识别字数 |
/// | --- | --- | --- |
/// | 0.5 | 23.3% | 171 |
/// | 0.3 | 33.1% | 237 |
/// | 0.2 | 41.2% | 288 |
///
/// 裸识别（不走 VAD）上限 303 字，0.2 补回的段落与裸识别文本对得上；
/// tts-* / noisy-tts-* 语料 CER 在 0.5 / 0.3 / 0.2 下无退化。取 0.2。
///
/// 整段 / 流式 / 云端门控共用这一份 —— 见 `vad_config`。
const VAD_THRESHOLD: f32 = 0.2;

/// 流式门控 VAD 的「一句话最长」阈值（秒）。
///
/// 与整段的 MAX_SEGMENT_SECONDS 不同是**有意的**：流式拿 VAD 只做静音门控
/// （判「现在是不是在说」），20 秒是门控的耐心上限 —— 连续说话到 20 秒时
/// sherpa 会收紧参数逼它找静音，好让端点规则有机会收句。
/// 整段拿 VAD 直接切句，阈值是 30 秒。
///
/// 除此之外，两边的 VAD 参数必须完全一致 —— 见 `vad_config`。
const STREAM_MAX_SPEECH_SECONDS: f32 = 20.0;

/// 两种模式共用的 VAD 配置。
///
/// **整段和流式必须用同一个函数建 VAD 配置**：两份字面量各改各的，
/// 断句行为就会在两个模式里分叉（同一段音频切出不同数量的句子）。
///
/// 唯一允许不同的是 `max_speech_duration` —— 两条路径用它的地方不同，
/// 见 MAX_SEGMENT_SECONDS 与 STREAM_MAX_SPEECH_SECONDS 的注释。
fn vad_config(model: Option<String>, max_speech_duration: f32) -> VadModelConfig {
    VadModelConfig {
        silero_vad: SileroVadModelConfig {
            model,
            threshold: VAD_THRESHOLD,
            min_silence_duration: VAD_MIN_SILENCE,
            min_speech_duration: 0.25,
            window_size: VAD_WINDOW as i32,
            max_speech_duration,
        },
        sample_rate: SAMPLE_RATE,
        num_threads: 1,
        provider: Some("cpu".into()),
        debug: false,
        ..Default::default()
    }
}

/// 云端模式的门控 VAD：参数与流式门控完全一致（同一个 `vad_config`）。
///
/// 云端模式不装整份流式模型，只要那份 2.3 MB 的 VAD —— 但参数不能另起一套：
/// 同一段音频在两种模式里切出的句子边界必须一样（见 `vad_config`）。
pub fn cloud_vad_config(model: String) -> VadModelConfig {
    vad_config(Some(model), STREAM_MAX_SPEECH_SECONDS)
}

/// 云端启动前验证 VAD：文件大小正确不等于 onnx 可用。
///
/// 这一步必须在录音前完成。否则 provider 已经声明客户端 commit，而核心
/// 循环拿不到 detector，就会退化成整段录音只在停止时提交一次。
pub fn validate_cloud_vad(config: &VadModelConfig) -> Result<(), String> {
    sherpa_onnx::VoiceActivityDetector::create(config, 60.0)
        .map(|_| ())
        .ok_or_else(|| crate::code(ErrorCode::CloudVadInvalid))
}

pub struct Engine {
    /// 这个引擎是照着哪份设置建的（判断能不能复用）。
    pub key: OfflineEngineKey,
    recognizer: OfflineRecognizer,
    vad: Option<VadModelConfig>,
}

impl Engine {
    pub fn new(paths: &ModelPaths, language: &str, itn: bool) -> Result<Self, String> {
        let mut config = OfflineRecognizerConfig::default();
        config.model_config.sense_voice = OfflineSenseVoiceModelConfig {
            model: Some(paths.model.clone()),
            language: Some(language.to_string()),
            use_itn: itn,
        };
        config.model_config.tokens = Some(paths.tokens.clone());
        config.model_config.num_threads = threads();
        config.model_config.provider = Some("cpu".into());
        config.model_config.debug = false;

        // 细节是模型路径（技术信息，不是展示文案）：字典里 model.loadFailed 要一个 {error}。
        let recognizer = OfflineRecognizer::create(&config)
            .ok_or_else(|| code_detail(ErrorCode::ModelLoadFailed, &paths.model))?;

        let vad = paths
            .vad
            .as_ref()
            .map(|_| vad_config(paths.vad.clone(), MAX_SEGMENT_SECONDS));

        Ok(Self {
            key: OfflineEngineKey {
                model_dir: paths.dir.clone(),
                language: language.to_string(),
                itn,
            },
            recognizer,
            vad,
        })
    }

    /// VAD 配置：整段模式「边录边识别」要用同一套参数（同样的断句行为）。
    pub fn vad_config(&self) -> Option<VadModelConfig> {
        self.vad.clone()
    }

    /// 对一段已经切好的句子直接解码（**不再跑 VAD**）。
    ///
    /// 边录边识别的路径下 VAD 在外层切句，这里再切一次会改变句子内部的边界，
    /// 所以单独提供一个「直接解码」的入口。
    pub fn recognize(&self, samples: &[f32]) -> String {
        decode(&self.recognizer, samples)
    }

    /// 从 VAD 里取出一段（含 pre-roll 回扩）。
    ///
    /// 返回 `(起点秒, 采样)`；VAD 里没有段了返回 `None`。`is_first` 用来保证
    /// pre-roll 只作用在第一段上。
    fn take_vad_segment(
        detector: &VoiceActivityDetector,
        samples: &[f32],
        is_first: &mut bool,
    ) -> Option<(f32, Vec<f32>)> {
        let segment = detector.front()?;
        let raw = segment.samples();
        let start_samples = segment.start() as usize;
        let mut from = start_samples;
        if *is_first
            && should_pre_roll(
                start_samples,
                &samples[..start_samples.min(samples.len())],
                raw,
            )
        {
            from = start_samples.saturating_sub(PRE_ROLL_SAMPLES);
        }
        *is_first = false;
        let end = (start_samples + raw.len()).min(samples.len());
        let audio = samples[from..end].to_vec();
        detector.pop();
        Some((from as f32 / SAMPLE_RATE as f32, audio))
    }

    /// 识别一段（可能是短句合并出来的）音频，追加到段落列表。
    fn push_decoded(&self, merged: &MergedSegment, segments: &mut Vec<Segment>) {
        let text = decode(&self.recognizer, &merged.samples);
        if !text.is_empty() {
            segments.push(Segment {
                text,
                start: merged.start,
                end: merged.end,
            });
        }
    }

    /// 转写 16 kHz 单声道样本；VAD 可用时按语音段切分，否则按 30s 窗口兜底。
    ///
    /// **这是「整条一次」的批处理路径**（探针、对比测试用），
    /// 跟生产管线的 `asr::OfflineSession` 是两套实现。差在两处，都是有意的：
    ///
    /// * 这里**没有 AGC**：生产路径的电平自动增益在 `record.rs` 里做，
    ///   这一层是纯逻辑，不碰音量。
    /// * 这里**有 30s 窗口兜底**，会话路径没有。会话路径靠 AGC 把偏小的
    ///   录音救回来（`audio::Agc`），一旦再给它加个兜底，
    ///   `quiet_pipeline_probe` 就分不出「AGC 还接着」和「AGC 被摘了」。
    ///
    /// 别把一边的东西顺手搬到另一边：改一边的时候想想另一边为什么没有。
    pub fn transcribe(&self, samples: &[f32]) -> Transcript {
        let started = Instant::now();
        let duration = samples.len() as f32 / SAMPLE_RATE as f32;
        let mut segments = Vec::new();

        if let Some(vad_config) = &self.vad {
            if let Some(detector) = VoiceActivityDetector::create(vad_config, 60.0) {
                detector.reset();
                let mut first = true;
                let mut merger = SegmentMerger::new();
                for chunk in samples.chunks(VAD_WINDOW) {
                    detector.accept_waveform(chunk);
                    while let Some((start, audio)) =
                        Self::take_vad_segment(&detector, samples, &mut first)
                    {
                        for merged in merger.push(start, audio) {
                            self.push_decoded(&merged, &mut segments);
                        }
                    }
                }
                detector.flush();
                while let Some((start, audio)) =
                    Self::take_vad_segment(&detector, samples, &mut first)
                {
                    for merged in merger.push(start, audio) {
                        self.push_decoded(&merged, &mut segments);
                    }
                }
                // 还在等的短句：收尾时定稿
                for merged in merger.flush() {
                    self.push_decoded(&merged, &mut segments);
                }
            }
        }

        if segments.is_empty() && !samples.is_empty() {
            // VAD 没切出内容（太短、太轻或纯噪音）时，直接按 30s 窗口兜底识别一次。
            let limit = (MAX_SEGMENT_SECONDS * SAMPLE_RATE as f32) as usize;
            for (index, window) in samples.chunks(limit).enumerate() {
                let text = decode(&self.recognizer, window);
                if !text.is_empty() {
                    let start = (index * limit) as f32 / SAMPLE_RATE as f32;
                    segments.push(Segment {
                        text,
                        start,
                        end: start + window.len() as f32 / SAMPLE_RATE as f32,
                    });
                }
            }
        }

        crate::asr::transcript_from(
            &segments,
            duration,
            started.elapsed().as_millis() as u64,
            &self.key.language,
        )
    }
}

fn threads() -> i32 {
    std::thread::available_parallelism()
        .map(|n| (n.get() / 2).clamp(1, 4) as i32)
        .unwrap_or(2)
}

use sherpa_onnx::{
    OnlineRecognizer, OnlineRecognizerConfig, OnlineStream, OnlineTransducerModelConfig,
};

use crate::models::StreamingPaths;

/// 流式模型词表里有的字。
///
/// 流式模型是 cjkchar **单字**词表（1426 个汉字）：热词按字编码 ——
/// sherpa 的 `EncodeHotwords` 逐字查符号表，任何一个字不在表里，**整条热词**
/// 就被跳过（sherpa 只会往 stderr 打一句 `Cannot find ID for token`，
/// 界面上看不出为什么没生效）。
pub fn streaming_vocab_chars(tokens_path: &str) -> HashSet<char> {
    let mut chars = HashSet::new();
    let Ok(text) = fs::read_to_string(tokens_path) else {
        return chars;
    };
    for line in text.lines() {
        let symbol = line.split_whitespace().next().unwrap_or("");
        let mut it = symbol.chars();
        // 单字符号才 usable —— `<blk>` / `<0xE7>` 这类多字符的跳过。
        if let (Some(ch), None) = (it.next(), it.next()) {
            if ch != '<' {
                chars.insert(ch);
            }
        }
    }
    chars
}

/// 把热词分成「模型能用」和「模型不认识」两拨。
///
/// 词表读不出来（文件缺失/损坏）时**全部当作能用** —— 宁可放行，
/// 也别因为读不到词表就把用户的术语表清空。
pub fn split_hotwords_by_vocab(
    hotwords: &[String],
    vocab: &HashSet<char>,
) -> (Vec<String>, Vec<String>) {
    if vocab.is_empty() {
        return (hotwords.to_vec(), Vec::new());
    }
    let mut usable = Vec::new();
    let mut ignored = Vec::new();
    for word in hotwords {
        if word.chars().all(|ch| vocab.contains(&ch)) {
            usable.push(word.clone());
        } else {
            ignored.push(word.clone());
        }
    }
    (usable, ignored)
}

impl StreamingEngine {
    /// 加载流式 Zipformer（中英双语，+ 可选的术语表热词）。
    ///
    /// 热词要求 `modified_beam_search`（greedy 不支持 context graph），没配词表时
    /// 保持 greedy，避免给不用热词的人平白加解码延迟。
    pub fn new(paths: &StreamingPaths, hotwords: &[String]) -> Result<Self, String> {
        // 模型不认识的字先剔掉：留着只会让 sherpa 跳过整条热词，
        // 还刷一屏 `Cannot find ID for token` 到 stderr。
        let vocab = streaming_vocab_chars(&paths.tokens);
        let (usable, ignored) = split_hotwords_by_vocab(hotwords, &vocab);
        if !ignored.is_empty() {
            log::warn(format!(
                "术语表里有 {} 条含模型不认识的字，不会生效：{}",
                ignored.len(),
                ignored.join("、")
            ));
        }
        let words = usable.join("\n");
        let use_hotwords = !words.trim().is_empty();
        let mut config = OnlineRecognizerConfig::default();
        config.model_config.transducer = OnlineTransducerModelConfig {
            encoder: Some(paths.encoder.clone()),
            decoder: Some(paths.decoder.clone()),
            joiner: Some(paths.joiner.clone()),
        };
        config.model_config.tokens = Some(paths.tokens.clone());
        config.model_config.num_threads = threads();
        config.model_config.provider = Some("cpu".into());
        config.decoding_method = Some(
            if use_hotwords {
                "modified_beam_search"
            } else {
                "greedy_search"
            }
            .into(),
        );
        if use_hotwords {
            // 用 config 级 hotwords_buf：per-stream 的 create_stream_with_hotwords 在本机
            // 实测对 cjkchar 模型不生效（文本不变），buf 方式可以。
            config.hotwords_buf = Some(words.as_bytes().to_vec());
            config.hotwords_score = 1.5;
        }
        config.enable_endpoint = true;
        config.rule1_min_trailing_silence = 2.4;
        config.rule2_min_trailing_silence = 1.2;
        // rule3 是「超过这个长度强制断句」：20 秒会把连续说话硬切一刀（实测 24.5s
        // 连续语音在 20.368s 触发）。真正的断句由 VAD 门控负责，这里只留兜底。
        config.rule3_min_utterance_length = 60.0;

        let recognizer = OnlineRecognizer::create(&config)
            .ok_or_else(|| code_detail(ErrorCode::ModelStreamLoadFailed, &paths.encoder))?;
        let vad = paths
            .vad
            .as_ref()
            .map(|path| vad_config(Some(path.clone()), STREAM_MAX_SPEECH_SECONDS));
        Ok(Self {
            key: StreamingEngineKey {
                hotwords: hotwords.to_vec(),
            },
            recognizer,
            vad,
        })
    }

    /// 静音门控用的 VAD 配置（模型缺失时为 None，退化为全量喂入）。
    pub fn vad(&self) -> Option<&VadModelConfig> {
        self.vad.as_ref()
    }

    pub fn new_stream(&self) -> OnlineStream {
        self.recognizer.create_stream()
    }
}

/// 标点模型（CT-Transformer），给流式定稿句补标点。
pub struct PunctuationEngine {
    punct: OfflinePunctuation,
}

impl PunctuationEngine {
    pub fn new(model: &str) -> Result<Self, String> {
        let config = OfflinePunctuationConfig {
            model: OfflinePunctuationModelConfig {
                ct_transformer: Some(model.to_string()),
                num_threads: 1,
                debug: false,
                provider: Some("cpu".into()),
            },
        };
        let punct = OfflinePunctuation::create(&config)
            .ok_or_else(|| code_detail(ErrorCode::ModelPunctLoadFailed, model))?;
        Ok(Self { punct })
    }

    /// 加标点；失败时原样返回，不影响主流程。
    pub fn apply(&self, text: &str) -> String {
        self.punct
            .add_punctuation(text)
            .filter(|out| !out.trim().is_empty())
            .unwrap_or_else(|| text.to_string())
    }
}

/// 流式模型句柄。
pub struct StreamingEngine {
    /// 这个引擎是照着哪份热词表建的（判断能不能复用）。
    pub key: StreamingEngineKey,
    pub recognizer: OnlineRecognizer,
    vad: Option<VadModelConfig>,
}

fn decode(recognizer: &OfflineRecognizer, samples: &[f32]) -> String {
    let stream = recognizer.create_stream();
    stream.accept_waveform(SAMPLE_RATE, samples);
    recognizer.decode(&stream);
    stream
        .get_result()
        .map(|r| clean(&r.text))
        .unwrap_or_default()
}

/// 测试用的流式引擎：没有 `VOICE_NOTES_STREAMING_MODEL_DIR` 就返回 None，
/// 调用方自己跳过整条用例。
#[cfg(test)]
pub(crate) fn streaming_engine_for_test() -> Option<Arc<StreamingEngine>> {
    let dir = std::env::var("VOICE_NOTES_STREAMING_MODEL_DIR")
        .ok()
        .map(PathBuf::from)?;
    let paths = crate::models::StreamingPaths {
        dir: dir.display().to_string(),
        encoder: dir.join("encoder.int8.onnx").display().to_string(),
        decoder: dir.join("decoder.onnx").display().to_string(),
        joiner: dir.join("joiner.int8.onnx").display().to_string(),
        tokens: dir.join("tokens.txt").display().to_string(),
        vad: [dir.join("silero_vad.onnx")]
            .into_iter()
            .find(|path| path.is_file())
            .map(|path| path.display().to_string()),
    };
    Some(Arc::new(
        StreamingEngine::new(&paths, &[]).expect("加载流式模型"),
    ))
}

// ──────────────────── 识别规则（pre-roll）────────────────────

#[cfg(test)]
mod tests;
