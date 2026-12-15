//! 麦克风采集（cpal）与重采样到 16 kHz 单声道。
//!
//! 缺口占位符（`[[gap:秒数]]`）的格式也在这里 —— 构造和解析都在这一处，
//! 别处不要另写一份正则（前端 `core.js` 的 `localizeText()` 负责本地化）。

use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, Sample, SampleFormat, SizedSample};
use serde::Serialize;
use tauri::{AppHandle, Emitter};

use crate::error_code::{code, code_detail, ErrorCode};

/// 未消费音频的上限（秒）。ASR 线程跟不上时丢掉最旧的，并在结果里标记缺口。
pub const MAX_PENDING_SECONDS: u32 = 60;
/// 电平环长度（采样数）：只用来算音量，必须和采集缓冲分开。
const LEVEL_RING: usize = 2048;
const LEVEL_INTERVAL: Duration = Duration::from_millis(60);

enum Cmd {
    Stop,
    Cancel,
}

/// 单测注入点：让采集流「打不开」。
///
/// 真机上没法稳定制造 cpal 的 play 失败（设备被占用、驱动报错都得撞上），
/// 但这条路径必须有人守 —— 静默的话排查方向会被带偏。
#[cfg(test)]
pub static FAIL_PLAY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// 采集缓冲：生产者（cpal 回调）写入，消费者（ASR 线程）取走即释放。
///
/// 内存不随录音时长增长 —— ASR 线程每轮 `take_new()` 取走新到的采样，
/// 旧采样立刻释放。超过 `MAX_PENDING_SECONDS` 还没被取走的部分会丢掉最旧的，
/// 并把丢弃数量报给调用方：调用方要在结果里标记缺口，不能静默丢。
#[derive(Clone)]
pub struct SampleQueue {
    samples: Arc<Mutex<Vec<f32>>>,
    /// 未消费采样的上限；None = 不限。
    limit: Option<usize>,
}

/// 一次取走的新采样。
#[derive(Clone, Debug, Default)]
pub struct NewAudio {
    /// 新到的采样
    pub samples: Vec<f32>,
    /// 因为超过上限而被丢弃的采样数
    pub dropped: u32,
}

impl SampleQueue {
    /// 有上限的缓冲：ASR 线程跟不上时丢最旧的（流式模式用）。
    pub fn new(sample_rate: u32) -> Self {
        Self::with_limit(Some(MAX_PENDING_SECONDS as usize * sample_rate as usize))
    }

    /// 指定上限的缓冲（测试用：可以把上限调得很小来触发丢弃）。
    pub fn with_limit(limit: Option<usize>) -> Self {
        Self {
            samples: Arc::new(Mutex::new(Vec::new())),
            limit,
        }
    }

    pub fn push(&self, samples: &[f32]) {
        let Ok(mut guard) = self.samples.lock() else {
            return;
        };
        guard.extend_from_slice(samples);
    }

    /// 当前还没被取走的采样数（诊断用：正常应该一直很小）。
    pub fn pending(&self) -> usize {
        self.samples.lock().map(|g| g.len()).unwrap_or(0)
    }

    /// 取走全部未消费的采样；超出上限时（最旧的）会被丢掉并计数。
    pub fn take_new(&self) -> NewAudio {
        let Ok(mut guard) = self.samples.lock() else {
            return NewAudio::default();
        };
        let mut dropped = 0u32;
        if let Some(limit) = self.limit {
            if guard.len() > limit {
                let excess = guard.len() - limit;
                guard.drain(..excess);
                dropped = excess as u32;
            }
        }
        NewAudio {
            samples: std::mem::take(&mut *guard),
            dropped,
        }
    }
}

/// 电平环：只保留最近一小段采样，用来算音量。
///
/// 必须和采集缓冲分开 —— 采集缓冲改成消费式之后就没有历史了，
/// 音量表去读它会恒读 0（看起来像麦克风坏了）。
#[derive(Clone, Default)]
pub struct LevelRing {
    samples: Arc<Mutex<Vec<f32>>>,
}

impl LevelRing {
    fn push(&self, samples: &[f32]) {
        let Ok(mut guard) = self.samples.lock() else {
            return;
        };
        guard.extend_from_slice(samples);
        if guard.len() > LEVEL_RING {
            let excess = guard.len() - LEVEL_RING;
            guard.drain(..excess);
        }
    }

    fn peak(&self) -> f32 {
        let Ok(buf) = self.samples.lock() else {
            return 0.0;
        };
        let tail = &buf[buf.len().saturating_sub(LEVEL_RING)..];
        if tail.is_empty() {
            return 0.0;
        }
        let rms = (tail.iter().map(|s| s * s).sum::<f32>() / tail.len() as f32).sqrt();
        (rms * 6.0).clamp(0.0, 1.0)
    }
}

/// 缺口占位符的前缀：识别跟不上、丢掉音频时插进文本里。
///
/// 后端只给占位符（`[[gap:秒数]]`），界面语言由前端渲染时决定
/// （前端 `core.js` 的 `localizeText()` → `t('record.gap', {seconds})`）。
/// 占位符前后拼句不加空格（后端 `asr::join_segments` 与前端 `joinText()` 一致）。
pub const GAP_MARKER_PREFIX: &str = "[[gap:";

/// AGC 的目标 RMS（16 kHz 单声道，幅度 ±1.0）。
///
/// 取值来自实测：正常电平的房间录音 RMS ≈ 0.0225，识别率 100%（724/724 字）；
/// 低于 0.02 就开始掉（-25 dB 那档只剩 64%）。目标定在 0.02 —— **够响的录音
/// 一个样本都不动**，只救偏小的。
const AGC_TARGET_RMS: f32 = 0.02;

/// AGC 的增益上限（≈ +30 dB）。
const AGC_MAX_GAIN: f32 = 32.0;

/// RMS 估计的时间常数（秒）。要够长 —— 句子之间的停顿不该把估计拉低，
/// 否则增益会一涨一落（pumping），停顿里的噪声被放大会误判成语音。
const AGC_RMS_TAU: f32 = 3.0;

/// 增益平滑的时间常数（秒）：增益本身也要跟着慢慢变，不能一块一块地跳。
const AGC_GAIN_TAU: f32 = 0.5;

/// 软限幅的边界（±1.0 之内，模型看到的是合法波形）。
const AGC_LIMIT: f32 = 0.99;

/// 输入电平自动增益（AGC）：把偏小的录音提到模型能稳定识别的电平。
///
/// **为什么非它不可**（2026-10-28 线上排查的结论）：
///
/// sherpa 的 Silero VAD 只有在语音概率**连续**高于阈值满 `min_speech_duration`
/// 才会触发（`sherpa-onnx/csrc/silero-vad-model.cc` 的 `IsSpeech()`）：
/// 概率一掉回阈值以下，攒的进度立刻清零。而**低电平录音的概率恰好在阈值附近抖**，
/// 于是永远触发不了 —— `voice-activity-detector.cc` 的非语音分支只 `buffer_.Pop(...)`，
/// 那段音频**静默消失**：日志、转写、界面上零痕迹，用户只看到「整段没转写」。
///
/// 实测（同一段真实房间录音，人为衰减到不同电平后的识别字数）：
///
/// | 电平 | 不处理 | 经过 AGC |
/// | --- | --- | --- |
/// | 正常（RMS 0.0225） | 724 字 | 724 字（一个样本都不动） |
/// | -25 dB | 465 字 | 723 字 |
/// | -30 dB | 94 字 | 717 字 |
/// | -35 dB | 0 字 | 717 字 |
///
/// 只在电平低于目标时才提，所以正常录音完全不受影响。
#[derive(Debug, Clone)]
pub struct Agc {
    /// 平滑后的 RMS 估计
    rms_est: f32,
    /// 当前增益（平滑过）
    gain: f32,
    /// 已经拿到过第一块音频（第一块直接建估计，不慢慢爬）
    primed: bool,
}

impl Default for Agc {
    fn default() -> Self {
        Self::new()
    }
}

impl Agc {
    pub fn new() -> Self {
        Self {
            rms_est: 0.0,
            gain: 1.0,
            primed: false,
        }
    }

    /// 处理一块 16 kHz 单声道采样（就地修改）。
    pub fn process(&mut self, samples: &mut [f32]) {
        if samples.is_empty() {
            return;
        }
        let rms = (samples.iter().map(|s| s * s).sum::<f32>() / samples.len() as f32).sqrt();
        let dt = samples.len() as f32 / crate::asr::SAMPLE_RATE as f32;

        if self.primed {
            let a = (-dt / AGC_RMS_TAU).exp();
            self.rms_est = a * self.rms_est + (1.0 - a) * rms;
        } else {
            // 第一块直接建估计：否则开头一两秒会按「太安静」慢慢爬增益，
            // 而那正是最容易被整段丢掉的部分。
            self.rms_est = rms;
            self.primed = true;
        }

        // 电平够了就不动 —— 这是「正常录音零影响」的关键。
        let target_gain = if self.rms_est >= AGC_TARGET_RMS {
            1.0
        } else {
            (AGC_TARGET_RMS / self.rms_est.max(1e-6)).min(AGC_MAX_GAIN)
        };
        let ag = (-dt / AGC_GAIN_TAU).exp();
        self.gain = ag * self.gain + (1.0 - ag) * target_gain;
        if self.gain <= 1.0 {
            return;
        }
        for sample in samples.iter_mut() {
            let x = *sample * self.gain;
            *sample = if x.abs() <= AGC_LIMIT {
                x
            } else {
                AGC_LIMIT * x.tanh()
            };
        }
    }

    /// 当前增益（只用于日志/测试）。
    pub fn gain(&self) -> f32 {
        self.gain
    }
}

/// 重采样到识别用的采样率（16 kHz）之后有多少采样。
pub fn resampled_len(samples: u32, sample_rate: u32) -> usize {
    (samples as u64 * crate::asr::SAMPLE_RATE as u64).div_ceil(sample_rate as u64) as usize
}

pub fn gap_seconds(dropped_samples: u32, sample_rate: u32) -> u32 {
    let rate = sample_rate.max(1);
    (dropped_samples as f32 / rate as f32).ceil().max(1.0) as u32
}

/// 识别跟不上、丢掉了一段音频时插进结果里的标记（语言中立占位符）。
pub fn gap_marker(dropped_samples: u32, sample_rate: u32) -> String {
    format!(
        "{GAP_MARKER_PREFIX}{}]]",
        gap_seconds(dropped_samples, sample_rate)
    )
}

/// `audio:error` 事件的载荷：`code` 是字典 key，`fatal` 表示是否要中断录音。
///
/// - `fatal: false` → 前端只弹提示，录音继续（丢掉音频的缺口提示）
/// - `fatal: true`  → 麦克风坏了之类，前端要停录音
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioErrorPayload {
    /// 字典 key（如 `record.micError`、`record.gapWarning`、`decode.partial`）
    pub code: String,
    /// 技术细节（系统错误文本、原因），不是展示文案
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    /// 丢掉的秒数（缺口提示用）
    #[serde(skip_serializing_if = "Option::is_none")]
    pub seconds: Option<u32>,
    /// 致命错误：前端要中断录音
    pub fatal: bool,
    /// 录音事件属于哪次会话；文件解码错误不属于录音，为 None。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub session_id: Option<u64>,
}

impl AudioErrorPayload {
    /// 只有错误码的提示（致命）。
    pub fn fatal(key: ErrorCode) -> Self {
        Self {
            code: key.to_string(),
            detail: None,
            seconds: None,
            fatal: true,
            session_id: None,
        }
    }

    /// 带细节的提示（致命）。
    pub fn fatal_detail(key: ErrorCode, detail: impl std::fmt::Display) -> Self {
        Self {
            code: key.to_string(),
            detail: Some(detail.to_string()),
            seconds: None,
            fatal: true,
            session_id: None,
        }
    }

    /// 缺口提示：不致命，录音继续。
    pub fn gap(seconds: u32) -> Self {
        Self {
            code: ErrorCode::RecordGapWarning.to_string(),
            detail: None,
            seconds: Some(seconds),
            fatal: false,
            session_id: None,
        }
    }

    /// 解码只完成一部分：不致命，但要把原因报给用户。
    pub fn partial(key: ErrorCode, detail: impl std::fmt::Display) -> Self {
        Self {
            code: key.to_string(),
            detail: Some(detail.to_string()),
            seconds: None,
            fatal: false,
            session_id: None,
        }
    }
}

pub struct Recorder {
    tx: mpsc::Sender<Cmd>,
    join: Option<thread::JoinHandle<()>>,
    queue: SampleQueue,
    error: Arc<Mutex<Option<String>>>,
    sample_rate: u32,
}

impl Recorder {
    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    /// 共享的采集缓冲：识别线程每次 `take_new()` 取走新到的采样。
    pub fn queue(&self) -> SampleQueue {
        self.queue.clone()
    }

    /// 结束录音。
    ///
    /// **不取走队列里的采样**：识别线程收尾时还要自己 `take_new()` 那一小段
    /// 尾巴（主线程先取走的话，句尾最后一个字会被切掉）。
    pub fn stop(mut self) -> Result<(), String> {
        let _ = self.tx.send(Cmd::Stop);
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
        if let Ok(mut guard) = self.error.lock() {
            if let Some(error) = guard.take() {
                return Err(error);
            }
        }
        Ok(())
    }

    #[cfg(test)]
    pub fn inject_error(&self, error: String) {
        if let Ok(mut guard) = self.error.lock() {
            *guard = Some(error);
        }
    }

    pub fn cancel(mut self) {
        let _ = self.tx.send(Cmd::Cancel);
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

impl Drop for Recorder {
    fn drop(&mut self) {
        let _ = self.tx.send(Cmd::Cancel);
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct LevelPayload {
    session_id: Option<u64>,
    level: f32,
}

/// 一个可用的输入设备。
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InputDevice {
    pub name: String,
    pub is_default: bool,
}

/// 列出系统里的输入设备（麦克风）。
pub fn list_input_devices() -> Vec<InputDevice> {
    let host = cpal::default_host();
    let default_name = host
        .default_input_device()
        .and_then(|device| device.name().ok());
    let Ok(devices) = host.input_devices() else {
        return Vec::new();
    };
    devices
        .filter_map(|device| device_entry(device.name().ok()?, default_name.as_deref()))
        .collect()
}

/// 一台设备能不能列出来：名字必须能按名字选中（`pick_device_name` 只做精确匹配），
/// 没有名字的设备列出来只会让人以为能选 —— 直接跳过。
fn device_entry(name: String, default_name: Option<&str>) -> Option<InputDevice> {
    if name.trim().is_empty() {
        return None;
    }
    let is_default = default_name == Some(name.as_str());
    Some(InputDevice { name, is_default })
}

/// 在设备名列表里挑一个：精确匹配才选它，其余情况用系统默认（返回 None）。
pub fn pick_device_name(requested: Option<&str>, available: &[String]) -> Option<String> {
    let wanted = requested?.trim();
    if wanted.is_empty() {
        return None;
    }
    available
        .iter()
        .find(|name| name.as_str() == wanted)
        .cloned()
}

/// 打开一次输入设备（不录音），用来提前触发系统的麦克风权限弹窗。
///
/// macOS 是在第一次真正打开输入流时才弹权限框的；放在界面渲染完之后调用，
/// 用户看到的是已经画好的界面，而不是对着白屏等弹窗。
pub fn probe_input(device: Option<&str>) -> Result<(), String> {
    // 打开再丢掉：系统权限是在打开输入流的时候触发的。
    let (stream, _, _) = build_stream(
        None,
        None,
        LevelRing::default(),
        Arc::new(Mutex::new(None)),
        device,
    )?;
    drop(stream);
    Ok(())
}

/// 打开默认输入设备开始采集；音频只留在内存里，停止后由调用方转写。
/// 采集缓冲是有界的：未消费的采样超过上限就丢最旧的（内存恒定）。
pub fn start(app: AppHandle, device: Option<&str>, session_id: u64) -> Result<Recorder, String> {
    start_with(Some(app), device, Some(session_id))
}

/// 与 [`start`] 相同，但不发 UI 事件（测试/无界面场景用）。
pub fn start_with(
    app: Option<AppHandle>,
    device: Option<&str>,
    session_id: Option<u64>,
) -> Result<Recorder, String> {
    let device = device.map(|name| name.to_string());
    let (tx, rx) = mpsc::channel::<Cmd>();
    let (ready_tx, ready_rx) = mpsc::channel::<Result<(u32, SampleQueue), String>>();
    let levels = LevelRing::default();
    let error: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));

    let thread_levels = levels.clone();
    let thread_error = error.clone();
    let join = thread::Builder::new()
        .name("microphone".into())
        .spawn(move || {
            let (stream, rate, queue) = match open_capture(
                app.as_ref(),
                session_id,
                thread_levels.clone(),
                thread_error.clone(),
                device.as_deref(),
            ) {
                Ok(parts) => parts,
                Err(err) => {
                    let _ = ready_tx.send(Err(err));
                    return;
                }
            };
            let _ = ready_tx.send(Ok((rate, queue)));
            let mut last_tick = Instant::now();
            loop {
                match rx.recv_timeout(LEVEL_INTERVAL) {
                    Ok(Cmd::Stop) | Ok(Cmd::Cancel) => break,
                    Err(RecvTimeoutError::Timeout) => {}
                    Err(RecvTimeoutError::Disconnected) => break,
                }
                if last_tick.elapsed() >= LEVEL_INTERVAL {
                    last_tick = Instant::now();
                    let level = thread_levels.peak();
                    if let Some(app) = &app {
                        let _ = app.emit("audio:level", LevelPayload { session_id, level });
                    }
                }
            }
            drop(stream);
            if let Some(app) = &app {
                let _ = app.emit(
                    "audio:level",
                    LevelPayload {
                        session_id,
                        level: 0.0,
                    },
                );
            }
        })
        .map_err(|e| code_detail(ErrorCode::ErrorRecordThreadFailed, e))?;

    match ready_rx.recv_timeout(Duration::from_secs(10)) {
        Ok(Ok((rate, queue))) => Ok(Recorder {
            tx,
            join: Some(join),
            queue,
            error,
            sample_rate: rate,
        }),
        Ok(Err(err)) => {
            let _ = join.join();
            Err(err)
        }
        Err(_) => {
            let _ = tx.send(Cmd::Cancel);
            let _ = join.join();
            Err(code(ErrorCode::RecordMicTimeout))
        }
    }
}

/// 打开采集流并开始播放。
///
/// 打不开必须报错：静默往下走的话，采集线程会「跑着但没有音频流入」，
/// 用户看到的是「有时长统计、电平恒 0、识别不出东西」——
/// 跟「电平太低」的现象一模一样，排查方向会被带偏。
fn open_capture(
    app: Option<&AppHandle>,
    session_id: Option<u64>,
    levels: LevelRing,
    error: Arc<Mutex<Option<String>>>,
    wanted: Option<&str>,
) -> Result<(cpal::Stream, u32, SampleQueue), String> {
    // 单测注入：真机上没法稳定制造 play 失败（设备被占用、驱动报错都得撞上），
    // 这里替掉整个「建流 + 播放」，走的错误路径跟真失败完全一样。
    #[cfg(test)]
    if FAIL_PLAY.load(std::sync::atomic::Ordering::SeqCst) {
        return Err(map_play_result(Err(cpal::PlayStreamError::DeviceNotAvailable)).unwrap_err());
    }
    let (stream, rate, queue) = build_stream(app, session_id, levels, error, wanted)?;
    // 播放失败要报出来，不能当作「已经在采了」。
    map_play_result(stream.play())?;
    Ok((stream, rate, queue))
}

/// 播放采集流的结果 → 错误码。
///
/// 单独抽出来是为了能测「打不开」的映射：真机上没法稳定制造 play 失败，
/// 但这条路径必须有人守（打不开还当成功，界面就变成「有录音、没内容」）。
fn map_play_result(result: Result<(), cpal::PlayStreamError>) -> Result<(), String> {
    result.map_err(|e| code_detail(ErrorCode::RecordMicOpenFailed, &e))
}

fn build_stream(
    app: Option<&AppHandle>,
    session_id: Option<u64>,
    levels: LevelRing,
    error: Arc<Mutex<Option<String>>>,
    wanted: Option<&str>,
) -> Result<(cpal::Stream, u32, SampleQueue), String> {
    let host = cpal::default_host();
    let device = find_device(&host, wanted)?;
    let supported = device
        .default_input_config()
        .map_err(|e| code_detail(ErrorCode::RecordMicConfigFailed, e))?;
    let sample_rate = supported.sample_rate().0;
    let channels = supported.channels() as usize;
    let format = supported.sample_format();
    let config: cpal::StreamConfig = supported.config();
    let queue = SampleQueue::new(sample_rate);

    let stream = match format {
        SampleFormat::F32 => make_stream::<f32>(
            &device,
            &config,
            channels,
            queue.clone(),
            levels.clone(),
            error.clone(),
            app.cloned().zip(session_id),
        ),
        SampleFormat::I16 => make_stream::<i16>(
            &device,
            &config,
            channels,
            queue.clone(),
            levels.clone(),
            error.clone(),
            app.cloned().zip(session_id),
        ),
        SampleFormat::U16 => make_stream::<u16>(
            &device,
            &config,
            channels,
            queue.clone(),
            levels.clone(),
            error.clone(),
            app.cloned().zip(session_id),
        ),
        SampleFormat::I32 => make_stream::<i32>(
            &device,
            &config,
            channels,
            queue.clone(),
            levels.clone(),
            error.clone(),
            app.cloned().zip(session_id),
        ),
        other => {
            return Err(code_detail(
                ErrorCode::RecordMicFormatUnsupported,
                format!("{other:?}"),
            ))
        }
    }
    .map_err(|e| code_detail(ErrorCode::RecordMicOpenFailed, format!("{format:?}: {e}")))?;

    Ok((stream, sample_rate, queue))
}

/// 按名字挑一个输入设备；挑不到就退回系统默认（和设置页的语义一致）。
fn find_device(host: &cpal::Host, wanted: Option<&str>) -> Result<cpal::Device, String> {
    // 只枚举一遍：枚举设备不是免费的，起录不该付两遍。
    let devices: Vec<cpal::Device> = host.input_devices().ok().into_iter().flatten().collect();
    let available: Vec<String> = devices
        .iter()
        .filter_map(|device| device.name().ok())
        .collect();
    match pick_device_name(wanted, &available) {
        Some(name) => devices
            .into_iter()
            .find(|device| device.name().map(|n| n == name).unwrap_or(false))
            .ok_or_else(|| code_detail(ErrorCode::RecordDeviceNotFound, name)),
        None => host
            .default_input_device()
            .ok_or_else(|| code(ErrorCode::RecordNoInputDevice)),
    }
}

fn stream_error_handler(
    context: Option<(AppHandle, u64)>,
    slot: Arc<Mutex<Option<String>>>,
) -> impl FnMut(cpal::StreamError) + Send + 'static {
    move |err: cpal::StreamError| {
        // 存进 error 槽的是错误码（前端查字典翻译），细节另存一份给事件载荷。
        if let Ok(mut guard) = slot.lock() {
            *guard = Some(code_detail(ErrorCode::RecordMicError, &err));
        }
        if let Some((app, session_id)) = &context {
            let _ = app.emit(
                "audio:error",
                AudioErrorPayload {
                    session_id: Some(*session_id),
                    ..AudioErrorPayload::fatal_detail(ErrorCode::RecordMicError, err)
                },
            );
        }
    }
}

fn make_stream<T>(
    device: &cpal::Device,
    config: &cpal::StreamConfig,
    channels: usize,
    queue: SampleQueue,
    levels: LevelRing,
    error: Arc<Mutex<Option<String>>>,
    context: Option<(AppHandle, u64)>,
) -> Result<cpal::Stream, cpal::BuildStreamError>
where
    T: SizedSample + Sample,
    f32: FromSample<T>,
{
    let mut capture = Capture {
        queue,
        levels,
        channels,
        mono: Vec::new(),
    };
    device.build_input_stream(
        config,
        move |data: &[T], _| capture.push(data),
        stream_error_handler(context, error),
        None,
    )
}

/// 采集回调里的工作区：复用 mono 缓冲，避免每块音频都分配一次 Vec。
struct Capture {
    queue: SampleQueue,
    levels: LevelRing,
    channels: usize,
    mono: Vec<f32>,
}

impl Capture {
    /// 多声道混成单声道，写进采集队列和电平环；F32/I16/U16 统一归一化到 -1..1。
    fn push<T>(&mut self, data: &[T])
    where
        T: SizedSample + Sample,
        f32: FromSample<T>,
    {
        let channels = self.channels.max(1);
        self.mono.clear();
        self.mono.reserve(data.len() / channels + 1);
        for frame in data.chunks(channels) {
            let mut sum = 0f32;
            for sample in frame {
                sum += f32::from_sample(*sample);
            }
            self.mono.push(sum / frame.len() as f32);
        }
        self.queue.push(&self.mono);
        self.levels.push(&self.mono);
    }
}

// ──────────────────── 缺口占位符 ────────────────────

/// 是不是缺口占位符（`[[gap:秒数]]`）——和前端 `core.js` 的 `isGapMarker()` 同一套规则。
///
/// 缺口是「丢掉了一段音频」的位置标记，不是句子：它前后都不加空格。
pub fn is_gap_marker(text: &str) -> bool {
    text.starts_with(crate::audio::GAP_MARKER_PREFIX)
}

/// 从缺口占位符里取出秒数（`[[gap:3]]` → 3）；不是占位符就返回 None。
///
/// 和前端 `core.js` 的 `GAP_RE`（`/\[\[gap:(\d+)\]\]/`）同一套规则。
pub fn gap_marker_seconds(text: &str) -> Option<u32> {
    let prefix = crate::audio::GAP_MARKER_PREFIX;
    let start = text.find(prefix)?;
    let rest = &text[start + prefix.len()..];
    let end = rest.find("]]")?;
    let digits = &rest[..end];
    if digits.is_empty() || !digits.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    digits.parse().ok()
}

/// 累积文本结尾是不是完整的缺口占位符——和前端 `core.js` 的 `GAP_END_RE` 同一套规则。
///
/// 前端是 `/\[\[gap:\d+\]\]$/`：占位符必须整段落在结尾，中间只能是数字。
pub fn ends_with_gap_marker(text: &str) -> bool {
    // 结尾不是 `]]` 就一定不是完整占位符（下面要求那个 `]]` 正好落在末尾）→ 先
    // O(1) 挡掉再做 rfind。`join_segments` 每拼一段都调一次，没有缺口时原来要把
    // 整段已拼文本扫一遍，长会话下是 O(n²)。
    if !text.ends_with("]]") {
        return false;
    }
    let prefix = crate::audio::GAP_MARKER_PREFIX;
    let Some(start) = text.rfind(prefix) else {
        return false;
    };
    let rest = &text[start + prefix.len()..];
    let Some(end) = rest.find("]]") else {
        return false;
    };
    if end + 2 != rest.len() {
        return false;
    }
    let digits = &rest[..end];
    !digits.is_empty() && digits.chars().all(|c| c.is_ascii_digit())
}

#[cfg(test)]
mod tests;
