# 工程待办（BACKLOG）

> 这份文档记**工程改进项** —— 门禁缺口、结构简化、中期升级。
> 与 [`REVIEW-CHECKLIST.md`](REVIEW-CHECKLIST.md) 分工不同：那份是**不变量 + 守卫**的固定作业面
> （审的是「有没有缺陷漏网」），这份是**「现状不够好」**的改进清单（审的是「能不能更好」）。
> 两份不要合并 —— 前者的条目是「必须守住」，后者的条目是「可以变好」，混在一起会稀释优先级。
>
> **当前状态**：**22 条里 13 条已归档**；BL-1（接 CI）与 BL-11（Linux 摸底）按 Hugh 的决定不做。
> 2026-11-28 代码两轮审查后追加 8 条（BL-15 ~ BL-22），已按性质归到对应档：
> 第一档补防线 5 条（BL-15 VAD 阈值守卫、BL-16 锁风格、BL-17 凭据扩散、BL-18 纯函数测试、BL-21 select 无障碍），
> 第二档结构简化 2 条（BL-19 事件转发、BL-20 大文件拆分），第三档 1 条（BL-22 MiMo-V2.6 评估）。
> 已归档 13 条：BL-2 格式门禁、BL-3 录音槽合并、BL-4 错误码类型化、BL-5 云端归一器、BL-12 经典脚本技术债（均 2026-11-24）、
> BL-8 前端纯函数单测、BL-10 日志轮转份数（均 2026-11-26）、BL-9 样式拆分、BL-7 MSRV 1.90、BL-6 云端质量基线、BL-13 provider 时间戳（均 2026-11-28）、
> BL-14 本地「一直在说话却没有输出」（诊断 2026-11-28、阈值修复 2026-11-29）、BL-19 离线事件转发（2026-12-01）。
> BL-20 的云端连接 UI 拆分已完成，测试文件整理仍待评估。
> 登记于 2026-11-23，来自一次全库分析（未改任何生产代码）。

## 怎么用

1. **每轮开工前**读一遍这份，挑一条做 —— 优先级就是下面的分档顺序。
2. **做之前**先立 OpenSpec change（见 [`../AGENTS.md`](../AGENTS.md)「OpenSpec 规划」）：
   这些改动多数动的是共享结构（`AppState`、错误码、门禁），先有 spec 再动代码。
3. **做完**回来把状态改成 ✅ 并写上「改了什么 / 在哪 / 怎么验的」，别删条目。
4. **发现新的**追加到对应档，编号续着往后（`BL-13`、`BL-14`……），别复用编号。

编号 `BL-*` 与 `RC-*` 两套，互不通用：`BL` 是改进项，`RC` 是不变量。

---

## 第一档：补防线（成本低，收益直接）

> BL-2 已完成（2026-11-24）；BL-1 暂不接 CI（理由见该条）。

### BL-1 · 把 `check:ui` 接进 CI ⬜

**现状**：`scripts/ui/check.mjs` 有 **239 项**界面断言（光标位置、撤销栈、云端列表行复用、
编辑区就地展开、默认窗口尺寸无纵向滚动条、焦点不落到 body……）。`check.yml` 的 frontend job
只跑六道纯 Node 门禁（i18n / deps / join / contract / bundle / async）—— **`check:ui` 不在里面**，
因为它要 Playwright WebKit。界面层的回归目前只靠本地手动跑。

**2026-11-24 决定：CI 暂不接。** 理由：接进 CI 的前置条件是**界面 mock 与真后端语义对齐**
（mock 更宽松 = 真实缺陷被挡住，CI 一旦变绿就给人「界面层已经守住」的错觉），而
RC-K25 / RC-K26 只对齐了三条语义（空 key = 不改 / 删活动项落点 / 未知 id 忽略），其余字段
**尚未用 mutation 逐条验过**。在验完之前接进 CI，只会把「mock 宽松」固化成「CI 绿」。
下一步要做的是那条 mutation 核验（见下面「做之前先立 change」的顺序），核验通过再谈接 CI。

**改法**（核验通过后）：frontend job 换 `runs-on: macos-latest`，加 `npx playwright install webkit` +
`npm run check:ui`；或单开一个 macOS 的 `ui` job 与前端门禁并行（推荐 —— 不拖慢纯 Node 那条）。
**注意**：浏览器二进制不在 npm 包里，CI 上必须显式装（`playwright` 只装驱动）。

**前置条件（重要）**：`scripts/ui/check.mjs` 的假 `__TAURI__` mock 必须先与真后端对齐。
RC-K25 已经做过一轮对齐（空 key = 不改 / 删活动项落点 / 未知 id 忽略），但那是**语义**对齐；
接进 CI 前要用 `mutation` 再验一遍 mock 与真后端在**其余**字段上是否一致（`check:contract`
已经查了 `Status` / `InputDevice` 的字段名 —— 实测两侧都是 34 个字段、无差集 —— 但查不到
**语义**漂移）。

**验证**：`npm run check:ui` 239/239；CI 上 WebKit 装好后跑通一次。

### BL-2 · 加 `cargo fmt --check` 门禁 ✅ 2026-11-24

**现状**：CI 有 clippy `-D warnings` 当门禁，**格式不检查**；`npm run check` 里也没有。

**改法**：
- CI（`check.yml` 的 rust job）：`cargo fmt --manifest-path src-tauri/Cargo.toml --all -- --check`
- `package.json` 加 `check:fmt`，并挂进 `npm run check` 的链里。

**注意**：`cargo fmt` 会重排整个仓库的 Rust 文件 —— 第一步是**先跑一遍 `--check` 看差多少**。
差得多就分两步走：先在一次专门的提交里格式化（不改逻辑），再挂门禁。

**做完了（2026-11-24）**：
- **格式化**：实测差异 **46 个文件 / 220 处** → 跑 `cargo fmt --all`，**单独成提交**
  （`3de5719`，只重排空白、换行与尾逗号，不改语义 —— 逐文件比对「去掉空白与注释后的
  token 流」确认差异只有尾逗号与 `{id}` → `{ id }` 这类 rustfmt 惯用形式）。
- **门禁**：`package.json` 加 `check:fmt`，挂进 `npm run check`（排在 `check:rust` 前 ——
  格式先过，秒级；再编译，分钟级）。**CI 没动**（与 BL-1 同批决定：CI 暂不接这两道）。
- **顺带修掉一个真缺陷**：`scripts/check-async.test.mjs` 里「把整段会话的构造挪回 async 路径
  会被抓住」那条自测用**逐字文本**匹配 `spawn_blocking` 块 —— `cargo fmt` 改掉缩进 / 换行后
  匹配不上，那条自测会**悄悄退化成「什么都没改」**（假绿）而不是报错。改成宽松正则 +
  一条断言确认替换真的发生了。
- **验证**：`npm run check` exit 0（八道：六道前端门禁 + `check:fmt` + clippy + 300 条 Rust 单测）；
  `npm run check:ui` **239/239**（格式化没影响界面行为）；`cargo fmt --check` 单独验过
  能变红（改一处缩进 → exit 1 并指出 `record.rs:163`）。

---

### BL-15 · VAD 阈值 0.2 的守卫与测试同源 ⬜

**现状**：`bb1074a` 把 VAD `threshold` 从 0.5 降到 0.2（远场带 BGM 的人声不再整段丢弃），
`AGENTS.md` 明写「`threshold` 恒 0.2，别按 Silero 官方默认调回 0.5」—— 但**没有任何断言钉住这个值**。
现有守卫 `both_modes_share_vad_params`（`engine/tests.rs:313`）只保证两条路径**一致**，不保证**值对**：
有人改回 0.5，它照样绿，而那个「外放 BGM 只出开头一段」的 bug 就复活了。

**另一个同源问题**：`record/tests.rs:85` 的测试 VAD 配置**硬编码 `threshold: 0.5`**，和生产
（0.2）分叉。那条测「VAD 只用来门控」的用例跑的是 0.5 的世界 —— 测试通过不能说明生产行为。

**改法**：
1. `engine/tests.rs` 的 `both_modes_share_vad_params` 加一条 `assert_eq!(threshold, VAD_THRESHOLD)`。
2. `record/tests.rs` 的 `vad_detector()` 改成复用生产的 `vad_config()`（或至少读 `VAD_THRESHOLD`），
   不要手写一份。

**验证**：mutation 自证 —— 把 `VAD_THRESHOLD` 改回 0.5 → 断言必须红；`cargo test --lib` 全绿。

**已实现（2026-12-15，按用户要求未运行测试）**：
- `engine/tests.rs` 的 `both_modes_share_vad_params` 补 `assert_eq!(offline.silero_vad.threshold, VAD_THRESHOLD)`。
- `record/tests.rs` 的 `vad_detector()` 改调 `crate::engine::cloud_vad_config()`（走生产 `vad_config()`）。
- 待跑 `cargo test --lib` 与阈值 mutation 后改 ✅。

### BL-16 · `audio.rs` 的锁处理风格统一（`stop()` 会 panic）⬜

**现状**：同一个文件里两种写法 —— `samples.lock()` 的 5 处用 `if let Ok(guard) = ...` 兜底，
但 `error.lock().unwrap()` 有 2 处（`audio.rs:367, 375`）用 `.unwrap()`。
`stop()` 是收尾路径的关键函数（`finish_recording` 调它），error 槽被 poison
（另一线程持锁时 panic 过）的话，`stop()` 自己 panic —— 用户看到「停止超时」而不是真实错误。

**改法**：两处 `.unwrap()` 统一成 `if let Ok(...)`，与同文件其余 5 处一致。
（`inject_error` 是 `#[cfg(test)]`，可以留 `unwrap`，但顺手统一更好。）

**验证**：`cargo test --lib` 全绿；mutation 自证无意义（改回 `unwrap` 不会红，这条是风格/稳健性统一）。

**已实现（2026-12-15，按用户要求未运行测试）**：`audio.rs` 的 `Recorder::stop` 与 `inject_error` 两处
`.unwrap()` 改成 `if let Ok(mut guard) = self.error.lock()`。待跑 `cargo test --lib` 后改 ✅。

### BL-17 · 凭据扩散面收口 ⬜

**现状**：两个独立的凭据暴露面：

1. **`Settings` 整体 clone 带 `api_key` 明文** —— `engine.rs:382` 的 `install_engine`：
   `settings.lock().map(|s| s.clone())` clone 了整个 `Settings`（含 `cloud_profiles[].api_key`
   明文），只为了读 `language` / `itn` / `model_dir` / `hotwords`。每次录音跑一次。
2. **`CloudProfile` derive `Debug`**（`settings.rs:52`）—— 今天没有任何 `{:?}` 打它，但只要
   有人加一行 `log::info(format!("{:?}", profile))` 就把 API key 写进日志。RC-K6 的源码级守卫
   只盯「日志脱敏」，不盯 `Debug` 输出。

**改法**：
1. `install_engine` 改成只取引擎身份需要的字段（或给 `Settings` 加 `engine_identity()` 方法），
   不整体 clone。
2. `CloudProfile` 手写 `impl Debug`，把 `api_key` 打成 `***`（与 `mask_secret` 同一口径）。

**验证**：`cargo test --lib` 全绿；mutation 自证 Debug 脱敏（加一个临时 `{:?}` 打印 → 输出不含 key）。

**已实现（2026-12-15，按用户要求未运行测试）**：
- `engine.rs` 新增 `EngineSettings` 快照（只含 `model_dir` / `language` / `itn` / `hotwords`），
  `install_engine` 锁内只取这四项，不再整体 clone `Settings`；设置锁中毒改为返回 `error.settingsState`。
  同步改了 `load_engine` / `ensure_streaming_engine` 与 `engine/tests.rs` 的两处测试闭包。
- `settings.rs` 的 `CloudProfile` 去掉 `derive(Debug)`，手写 `impl Debug` 用 `mask_secret(&api_key)` 打码；
  `settings/cloud_tests.rs` 新增 `debug_output_masks_the_credential`。
- 未覆盖：`status_of` / `start_*` 里的 `state.settings()` 仍整体 clone（后续可单独处理）。
- 待跑 `cargo test --lib` 与 Debug mutation 后改 ✅。

### BL-18 · `overlap_cut` / `is_merge_punct` 补测试 ⬜

**现状**：超长句（>90 秒窗口）合并时**裁掉公共前缀**的纯函数 `overlap_cut`（`asr.rs:193`）
测试引用 **0 次**，它调用的 `is_merge_punct` 同样 0 次。`merge_transcripts` 有 4 次引用，
但那是粗粒度 —— `overlap_cut` 的字节边界逻辑（`next_bytes` 映射、`MIN_OVERLAP_CHARS..=max`
反向扫描）恰恰最容易在全角/emoji 上写错。

**改法**：给两个纯函数直接补断言（边界值、全角、emoji、无重叠、重叠超过上限）。

**验证**：`cargo test --lib` 全绿；mutation 自证 —— 把 `MIN_OVERLAP_CHARS` 或反向扫描改坏 → 断言红。

**已实现（2026-12-15，按用户要求未运行测试）**：`asr/merge_tests.rs` 新增 8 条断言：标点判定
（ASCII / 全角 / 非标点）、无重叠、ASCII 标点 / 全角标点落在重叠区、emoji 字节映射、
恰好 4 字 / 3 字边界、重叠覆盖整个 `next`、重叠超过 `MAX_OVERLAP_CHARS` 封顶。
待跑 `cargo test --lib` 与 mutation 后改 ✅。

### BL-21 · `select.js` 补 `role="listbox"` ⬜

> 2026-12-15 核实：`src/select.js:96,101` 已有 `role="listbox"` / `role="option"`（代码已做，仅缺验证记录；待跑 `check:ui` 后改 ✅）。

**现状**：`select.js` 自绘下拉声明了 `aria-haspopup="listbox"`、`aria-expanded`、`aria-selected`，
键盘也可达（`keydown`），但弹层本身没有 `role="listbox"` —— 屏幕阅读器拿到的是一个无角色容器。

**改法**：弹层加 `role="listbox"`，选项加 `role="option"`。**纯属性，不改行为。**

**验证**：`check:ui` 不变（239/239）；`check:deps` 全绿。

## 第二档：结构简化（收益明确，但要动共享结构）

### BL-3 · 四个录音槽合并成一个 ✅ 2026-11-24

**做完了**：四个槽（采集器 + 流式 / 整段 / 云端三个会话槽）→ **一个** `Session { recorder, run, mode }`。
- **核实后的关键事实**（立项时才发现）：三个会话槽装的**全是 `RecordingRun`**（停止信号 + 结果通道）——
  真正的识别会话对象在「开始录音」时就被移进识别线程的闭包里了，槽里并没有会话。
  而三个槽类型完全相同、`register_slots` 第二参数是泛型 → **写错槽编译不报错**，也没测试盯
  （守卫全是泛型 `u8` 测试）。后果是停止路径走错分支：超时秒数（20/20/30）、失败文案、
  云端那套「断连保句」全错。
- 合并后：登记**一次写**（「两槽一起登记」的双锁协议随之消失）；`finish` / `cancel` 收成 `Session` 的方法
  →「先停采集、再停线程」的顺序由调用方排不错；`Session` 的 `Drop` 兜底置 `stop`/`discard`
  （`Recorder` 的 `Drop` 只关麦、**不置 `stop`** → 不兜底会「麦克风关了、线程空转」）；
  `stop` / `cancel` 各拿一半的 split-brain 顺带消掉（单槽 take 后要么全拿到、要么全拿不到）。
- **顺带改名**：三个编排函数原本 `run_offline` / `run_streaming_core` / `run_cloud_streaming_core`
  —— **前两个都是本地跑的**，只有第三个不是，名字把「本地 vs 云端」藏起来了。改成
  `run_local_offline` / `run_local_streaming` / `run_cloud_streaming`（`SessionMode` 变体同步）。
  `asr.rs` 的 `OfflineSession` / `OfflineEvent` **不动** —— 那是 sherpa-onnx 的官方术语
  （offline ASR = 整段识别器），跟随上游才不错位。
- **守卫**：RC-J1 的五条改成守同一件事的新形态；另补两条 mutation 可验的 ——
  「护句尾的 stop 顺序」（真麦克风测试默认跳过，跑不到等于没守卫 → 用源码级守卫）与
  「每个 `start_*` 登记的 mode 与它跑的识别核心一致」。**四条 mutation 均已验证变红**。
- **验证**：`cargo test --lib` 300 → **303 passed**；`npm run check` 全绿；`npm run check:ui` **239/239**。
- **选型经两份独立复核**（Codex + Claude agent）：两份都推荐单槽；复核指出了原 design 的两处论证错误
  （「今天有类型保证」不成立；耦合点是 `Recorder`↔`SampleQueue`↔ASR 线程而非 run）与一条漏掉的耦合
  （`RecordingRun` 没有 `Drop`）。

**现状**：`engine.rs` 的 `AppState` 有四个录音相关槽 ——
`recorder`（采集器）、`stream`（流式会话）、`offline_session`（整段会话）、`cloud_session`（云端会话），
外加两套下载标志（`downloading` / `downloading_streaming`）。

**动机**：`record.rs` 的 `register_slots` 要求「采集器槽与会话槽**一起**登记」，
因为只写一个会让识别线程永远收不到 stop（线程泄漏、麦克风不关、语言/ITN 永久锁死）——
**这个坑本身就是多槽设计的成本**。RC-J1 靠「先拿齐两把锁再写」把它守住了，但代价是
每个 `start_*` 都要维护这个不变量。

**改法**：单个 `session: Option<Session>`，`Session` 带 `mode: enum { Offline, Streaming, Cloud }`，
登记变成一次原子操作。

**代价与风险**：`lib.rs` 的 `stop_recording` 现在是三分支（流式 / 云端 / 整段），
要重写；`finish_recording` 的超时语义**分模式不同**（流式 20 秒、整段 30 秒），合并时别抹平。
**收益与风险都中等，需要一整段不被打断的时间。**

**验证**：改完重跑 RC-J1 的五条守卫（`record/tests.rs`）+ `cargo test --lib` 300 条 +
`npm run check:ui` 239 项。

### BL-4 · 错误码从字符串改成类型 ✅ 2026-11-24

**做完了**：新增 `src-tauri/src/error_code.rs`（`ErrorCode` 枚举 + `code()` / `code_detail()`），
**79 个变体**，162 处调用点全部改掉。
- **枚举不是字符串**：`code()` / `code_detail()` 只收 `ErrorCode` → 拼错 key **编译不过**。
  这正是 BL-4 的动机：`check:i18n` 查得了「key 在不在字典里」，查不了**比较逻辑用错了 key**
  —— `is_stop_failed` 拼成 `record.stopFaild` 时守卫不红，真机上超时文案换不上。
- **变体 → key 的映射是显式的 match**（`ErrorCode::key()`，唯一真值源）：
  `Display` 与 `from_key` 都走它，两份表不会漂。
- **对外契约不变**：输出仍是 `key` / `key:细节`，前端 `core.js` 一行没改。
  核对过 HEAD 的 **77 个 key 一个不缺、一个不多**（`error.engineState` /
  `error.streamEngineState` 是 `install_engine` 的 `lock_error` 参数，
  字面量在调用点 —— 我第一遍扫描漏了它们）。
- **比较逻辑改枚举**：`is_stop_failed` / `is_cancelled` 走「字符串反查枚举」，
  带细节 / 不带细节都认得出（结论不变）。
- **门禁跟着改**（`check:i18n`）：扫描源从「调用点字面量」改成「**枚举的 key 表**」——
  错误码是类型了，调用点没有字面量可扫，不改的话这条检查等于失效。
  `download.cancelled`（内部哨兵，不进字典）**显式豁免**，忘了登记门禁就会红 ——
  那正是我们要的。
- **守卫**：新增 5 条（`error_code/tests.rs`）—— key 形状、反查与 `Display` 同表、
  key 不重复、`ALL_ERROR_CODES` 覆盖每个 key、未知 key 返回 `None`。
  另补门禁自测 2 条。**mutation 验证**：枚举里的 key 改错 → 门禁红；
  `is_stop_failed` 改成比错枚举 → 用例红。
- **验证**：`cargo test --lib` 303 → **308 passed**；`npm run check` 全绿；`npm run check:ui` **239/239**。

**现状**：`crate::code("record.micError")` / `code_detail("record.micError", e)` 返回
`"record.micError"` / `"record.micError:细节"`，**靠 `:` 分隔文本**再 `split(':')` 判断类型
（`record.rs` 的 `is_stop_failed` 就是这么写的）。字符串拼接当错误码用，编译器拦不住拼错的 key。

**改法**：定义 `ErrorCode` 枚举 + `Display`（输出格式不变，对外契约不动），
`is_stop_failed` 改成枚举比较。

**为什么值得做**：`check:i18n` 能查 key 在不在字典里，**查不了比较逻辑用错了 key** ——
`is_stop_failed` 拼错成 `record.stopFaild` 时，守卫不会红，只在真机上超时文案换不上。

**验证**：改完 `cargo test --lib` 300 条（`record/tests.rs` 的 `stop_failed_is_recognised_with_and_without_detail`
等直接覆盖这条）+ `npm run check:i18n`（后端错误码扫描要跟着调整扫描方式）。

### BL-5 · 云端中间结果归一器：让火山也走，或收窄抽象 ✅ 2026-11-24

**现状**：`asr/cloud/partial.rs` 是通用的归一器（三种归一档 `Delta` / `Preview` / `Range`），
但**只有 Realtime 一个消费者** —— 火山与阿里都绕过它，映射器直接产出 `CloudEvent::Partial`。
当前状态是「抽象成本已付、收益未收」。

**两条路，二选一**：
- **A：让火山也走归一器** —— 火山是 `Preview` 语义（确认前缀为空、整句就是草稿），
  映射很直接。好处是三家统一走一条路，将来接讯飞（`Range`）/ 百度（`Preview`）有现成的路。
- **B：把归一器降级成 Realtime 内部实现** —— 少一层抽象。代价是将来接第四家时要重新抽。

**建议 A**（协议形态是硬事实，`CLOUD.md` 已经把三家的形态列成表了，归一器本来就是为这个设计的）。

**做完了（2026-11-24）· 选了 A 的「只做火山」**：
- 火山的映射器不再直接产 `CloudEvent::Partial`，改为产 `VolcengineEvent::Partial(PartialUpdate::Preview { confirmed: "", draft: 整句 })`
  —— 火山的协议形态本就是「确认前缀为空、整句都是草稿」；provider 层建 `PartialAccumulator`（火山无句 id → **单桶**）做归一，
  定稿时清桶。**对外行为逐字不变** —— 改的是「谁做归一」，不是「归一成什么」。
- **阿里不动**：它的 `stash` 属于**下一句**的 `sentence_id`，与火山的单桶形态结构上不同（要归一阿里得处理交错语义）。
- `PartialUpdate::Preview` 的 `#[allow(dead_code)]` 解除 —— 火山在非测试代码里真构造它了。
- **mutation 验证查出两条既有守卫是空测**：
  ① 「`Preview` 的 confirmed/draft 互换」守不住（归一器是 `format!("{confirmed}{draft}")`，两种拼法结果相同 —— **这条守不住是对的**，它不是缺陷）；
  ② 「映射器改用 `Delta` 档」只有 `indefinite_sentence_maps_to_partial` 变红，**核心守卫 `partial_is_a_whole_sentence_replacement` 反而全绿**
  （`Preview` 与 `Delta` 在「第二次比第一次短」的样例上表现一样）→ 补两条新守卫：
  `mapper_emits_the_declared_normalization_tier`（直接看映射器产出的**归一档**）与
  `finalized_sentence_clears_the_normalizer_bucket`（直接测归一器的**桶状态** —— 火山 `Preview` 档是整句替换，残留在文本上看不出来）。
  两条新守卫都经 mutation 验证承重（`Preview`→`Delta`、不清桶，各自变红）。
- **验证**：`cargo test --lib` 300 → **302 passed**；`npm run check` 全绿（含新增的 `check:fmt`）；`npm run check:ui` **239/239**。

---

### BL-19 · 事件转发重复收口 ✅ 2026-12-01

`record::offline_event_on_timeline` 统一处理常规 `push`、尾包 `push` 和 `finish` 的 `OfflineEvent`。调用处保留各阶段的 `discard` 检查；`lib.rs` 统一构造 segment 和 silent hint 载荷，录音缺口提示仍先于 segment，文件转写只转发 segment。带模型的离线尾包和缺口测试通过。

> 口径修订（2026-12-01，Hugh 决定改口径）：5 处重复收成**每层一处**（`record.rs` 时间轴换算、`lib.rs` 事件路由）即计达标。
> 原验证行「新增事件变体只改一处就能编译过」**不适用** —— 满足它需要变体自带时间轴/路由行为，与现有分层冲突。

### BL-20 · 大文件按职责拆分（云端连接 UI 已完成，测试文件待评估）

- 2026-12-01：`src/cloud-profiles.js` 集中管理 provider、草稿、列表行、事件绑定与焦点。`app.js` 初始化时传入状态更新回调，`status.js` 重绘时传入当前 `Status`。`check:deps`、`check:contract` 和 WebKit 251/251 通过（验证口径里的 239/239 是登记时的条数，251 是 2026-12-01 云端连接编辑修复批（RC-K19/K20）加检查项后的条数，不是丢测试）。
- 待评估：`src-tauri/src/asr/cloud/tests.rs` 的测试组织。可按测试覆盖的会话行为与 provider 职责分组。

## 第三档：中期升级

### BL-6 · 云端模式补质量基线 ✅（2026-11-28）

**原来缺什么**：本地有 `src-tauri/tests/quality_gate.rs`，云端**质量这一维完全空白** ——
协议层单测守的是「帧解得对不对」，不是「认得准不准」；`CLOUD.md` 的「终点偏长」表
（火山 1.28 s、阿里 1.71 s）也只是文档，改协议时没人会红。

**改了什么 / 在哪**：新增 `src-tauri/src/asr/cloud/quality.rs` + `quality/tests.rs`
（`#[cfg(test)]`，`cargo test --lib` 内跑，不扩大公开 API）。走生产路径
`CloudStreamingSession`（建连 → 20 ms 分批喂 → `force_end` → `finish` → 收迟到 final）：
1. TTS 20 条聚合 CER，**一家一个上限**（火山 ≤ 65%、阿里 ≤ 20%，各按实测 +10pp 取整；
   `VOICE_NOTES_MAX_CLOUD_CER` 可覆盖）；设了本地流式模型时再加一条「不得比本地基线 + 20pp 更差」。
2. 真人 fixture `tests/fixtures/zh.wav` 的 CER ≤ 25% —— TTS 是域外语料，这条才是门禁的「牙齿」。
3. **本地轴终点上界**（`last_sentence_end_tracks_the_local_audio_clock`）：第一条 TTS + 1.5 s
   静音，最后一句的**本地轴**终点与音频末点差 ≤ 3 s。它守的是本地时钟没被截断/漂走，
   **不是** provider 侧的服务端终点偏长（那要读 `end_ms`，生产路径不读）。
   mutation 自证：`force_end` 的终点减 4 s → 红（差 -4.00 s）。
4. 没 key / 没语料**跳过并打印原因**，不是失败；key 只从
   `VOICE_NOTES_VOLCENGINE_KEY` / `VOICE_NOTES_ALIYUN_KEY` 读。

**怎么验的**（2026-11-28，本机 Apple Silicon，真 key，跑两轮）：
火山 TTS 聚合 **54.20% / 54.20%**、阿里 **6.30% / 7.14%**；两家真人 fixture 都是 **0%**；
终点差两家都是 **0.00 s**；本地流式基线 43.28%。负向验证：`VOICE_NOTES_MAX_CLOUD_CER=50`
→ 用例红（火山 55.04% > 50%），改回后绿。跑法与实测表见
[`HOW_TO_VERIFY.md`](HOW_TO_VERIFY.md)「云端质量门禁」。

**哪些没验 / 边界**：
- **不进 CI**（真 key、联网、约 90 s、服务端计费）—— 与 `quality_gate.rs` 同一取舍。
- **复现不了 `CLOUD.md` 表里的 1.28 s / 1.71 s**：那两个数字要读 provider 时间戳，生产路径
  刻意不读（`Final` 的 `start_ms` / `end_ms` 两家都是 `None`）。门禁只钉住本地轴终点这一侧。
- **火山在 `say` 合成音上只有 ~54%**：单变量实验排除了驱动因素 —— 尾静音 1→3 s（54.62%）、
  每批 20→200 ms（54.20%）都不变；四条空结果文件连 Partial 都不回，而同音频本地整段 0%、
  阿里正常，**本地流式 Zipformer 也认得很差** —— 是这批 Flo 合成音对**流式模型**域外，
  阿里的大模型才扛得住。因此火山的阈值很松，只抓整体崩坏。
- **喂入粒度与生产不同**：门禁默认 20 ms/批（`VOICE_NOTES_CLOUD_CHUNK` 可改），生产
  `record.rs` 是 60 ms/批；线上帧长由 provider 决定（火山 200 ms、阿里 100 ms），
  实测 20→200 ms 结果不变。
- **README「已知限制」已同步**：改成「有本地门禁、要真 key、CI 不跑」，并提示火山 TTS 基线偏低。

### BL-7 · 评估提升 Rust MSRV ✅ 2026-11-28

**现状**：`Cargo.toml` 声明 `rust-version = "1.78"`，**两个依赖被它卡住**：

| 依赖 | 现在 | 目标 | 目标版的要求 |
| --- | --- | --- | --- |
| `symphonia` | 0.5 | 0.6 | Rust **1.85** |
| `tokio-tungstenite` | 0.28 | 0.30 | Rust **1.85** |

`symphonia` 是后端解码器（mp3 / wav / flac / ogg / m4a / mp4 / mov），
`tungstenite` 是云端 WebSocket 客户端 —— 两个都是不能丢的核心路径。

**为什么现在评估**：1.85 已经是 2024 年的稳定版，两年过去还在 1.78 上意味着**主动放弃了**
所有需要新 MSRV 的 crate 版本。这不是「现在有问题」，是**未来的阻塞点**。

**风险**：`symphonia` 0.6 改过 API，`tungstenite` 0.30 动过 TLS 配置 ——
两个都要带真模型 / 真服务跑一遍，不是改个版本号就完事。

**建议**：单独排一次评估（升级 + 全量 `cargo test --lib` + `check:ui` + 三家 provider 的真机冒烟），
不要和别的改动混在一个提交里。

**做完了**（2026-11-28，分支 `bytes-astra/bl7-msrv`，基线 `7a9ed96`；OpenSpec `2026-11-28-msrv-1-85`）：
- `src-tauri/Cargo.toml`：`rust-version` 1.78 → **1.90**；`symphonia` 0.5 → **0.6**（锁定 0.6.1）；
  `tokio-tungstenite` 0.28 → **0.30**（锁定 0.30.0）。
  **1.90 的依据**：`cargo metadata --manifest-path src-tauri/Cargo.toml --format-version 1`
  实测依赖树里 `rust_version` 最高的一批全是 1.90（`tauri 2.12.5`、`tauri-utils 2.10.2`、
  `tauri-runtime-wry 2.12.3`、`tauri-runtime 2.12.2`、`tauri-plugin-fs 2.7.1`、
  `tauri-plugin-dialog 2.8.3`、`tauri-plugin-clipboard-manager 2.5.0`、`tauri-plugin 2.7.2`、
  `tauri-macros 2.7.4`、`tauri-codegen 2.7.4`、`tray-icon 0.25.1`）。
  两个被升级依赖本身只要求 1.85，但声明值必须覆盖整棵依赖树，否则仍是谎报。
- `src-tauri/src/decode.rs`：迁移到 symphonia 0.6 API —— `Probe::probe()`、
  `default_track(TrackType::Audio)`、`make_audio_decoder()`、`next_packet() -> Ok(None)`、
  `GenericAudioBufferRef::samples_interleaved()`；`SampleBuffer` 在 0.6 已移除。
  对外契约（`decode.*` 错误码、截断警告、16 kHz 单声道输出）不变。
- 云端 WebSocket：`tokio-tungstenite` 0.30 无源码级变化，三个 provider **零改动**。
- **`manual_repeat_n`**：MSRV 越过 1.82 后，clippy 的 MSRV 感知 lint 在 3 处触发
  （`record/tests.rs`、`tests/offline_long_probe.rs`、`tests/vad_long_probe.rs`）。
  已把 `std::iter::repeat(x).take(n)` 换成 `std::iter::repeat_n(x, n)`（语义等价，Rust 1.82 稳定）。
  这不是豁免 lint，而是按新 MSRV 使用新版 API。
- 文档：`README.md`（Rust 1.90+）、`docs/BACKEND.md`（symphonia 0.6）。

**怎么验的**：`cargo clippy --all-targets -- -D warnings` **exit 0**（无任何 `-A`）；
`cargo test --lib` **319 passed / 0 failed**（与基线一致）；设真模型目录后同样 **319/319**；
`cargo test --test decode_smoke` **5/5**（wav + m4a/AAC + 损坏文件）；`cargo fmt --check` 通过；
`npm run check` **exit 0**；`npm run check:ui` **239/239**。
**未验**：云端三家真机冒烟（未设 key，且本任务不读取 `settings.json`）；
1.90 的实机编译未验（本机只有 rustc 1.99.0，无法降到 1.90 验证）。

### BL-8 · 前端补纯函数单元测试层 ✅ 2026-11-26

**做完了**（提交 `3c60058` + 文档 `c989420`，在 main 上做的，不是本分支）：
- 新目录 `scripts/frontend/`，`node --test` 跑，**43 条断言**；新增门禁 `check:frontend` 挂进 `npm run check` 与 CI 的 `frontend` job。
- 沙箱补上 `window` / `document` / `navigator` / `localStorage`，按浏览器顺序加载**真的字典**（`locales/*.js` 再 `i18n.js`，用 `new Function`）。
- 覆盖 `fmtDuration` / `fmtBytes` / `gapText` / `joinText` / `localizeText` / `fmtError` / `buildFileName`；`pctOf` 决定不测（逻辑太浅）。
- 沙箱自带守卫（`sandbox.test.mjs`）：字典非空、`t` 查得到 key、切语言生效、两次 import 拿到不同实例。
- 不变量编号 **RC-M1**（REVIEW-CHECKLIST 新增 M 组）。

**现状**：前端只有门禁脚本与界面断言，**没有纯函数的单测层**。
`core.js` 的 `joinText` 被 `check:join` 守着（两份实现逐条比对），
但 `fmtDuration` / `fmtBytes` / `pctOf` / `localizeText` / `mask` 这类纯函数**没有直接断言**。

**改法**：用 Node 内置的 `node:test`（仓库已经在用 —— `scripts/check-*.test.mjs` 都是它），
把 `src/` 里的纯函数抽到一个可被 Node 直接 import 的位置（或加一个薄适配层），
逐个补断言。**不引入打包器** —— 这是 `FRONTEND.md` 的硬约束。

**优先级最低**：这些函数的输入域都很窄、界面断言间接覆盖了一部分。
只有当某个函数出过一次错、且当时没被任何守卫抓住时，才把它排上来。

### BL-9 · 拆分 `src/style.css` ✅ 2026-11-28

**现状（拆分前）**：`src/style.css` **1358 行**，是前端最大的单文件（`status.js` 805、`app.js` 498、
`core.js` 369 次之）。

**改法**：按「布局 / 组件 / 主题变量 / macOS 原生层」拆成几份 `@import`。

**代价**：`@import` 会让 `check:ui` 的截图需要重新校一遍，`npm run shots` 的 10 张 README 截图
可能要重出。收益是可维护性 —— **优先级低，不急**。

**已完成（2026-11-28）**：拆成 **8 个保序分片** —— `tokens`（67 行）/ `base`（57）/
`components`（469）/ `lists`（137）/ `controls`（166）/ `motion`（13）/ `shell`（332）/
`select`（117），`src/style.css` 只剩原生 `@import` 入口，`src/index.html` 不变。
**没有按主题重新归类**：原文前后两段存在同名规则重复定义（`.app` / `html, body` / `.brand` /
`.history-list` / `.settings-foot`），重排会改变层叠结果，所以按原文注释边界**连续切片**。

验证：按 `@import` 顺序拼接 8 个分片，与基线 `src/style.css` **逐字节一致**
（sha256 `585a31cc…608cac`，36109 字节）；`npm run check` 全绿；`npm run check:ui` **239/239**
（与拆分前相同）；`npm run shots` 重出后 10 张里 7 张字节相同，另外 3 张（`history` / `recording` /
`streaming`）的微小差异在**同一份代码重跑**时同样出现（`Math.random` 波形 / `Date.now` 历史时间 /
流式时序），与拆分无关，**未提交新截图**。文档见 [`FRONTEND.md`](FRONTEND.md)「样式组织」。

### BL-10 · 日志轮转多留几份 ✅ 2026-11-26

**做完了**（提交 `f4e6345` + 文档 `4f12dc6`，在 main 上做的，不是本分支）：
- 轮转文件改成带时间戳的 `voice-notes.log.2026-11-26-14-03-22` —— 定宽格式字典序 = 时间序，排序不依赖 mtime。
- 触发条件加**跨天**（靠当前日志最后一次写入时间判定，重启后仍成立）。
- 保留最近 **5 份**（`KEEP_ROTATED`），超出淘汰最旧。
- 判定抽成纯函数 `should_rotate(size, modified, now)`，四个分支不碰文件系统就能测。
- 旧格式 `voice-notes.log.1` 解析不出时间戳 → 排序键最小 → 升级后自然淘汰，不需要迁移代码。
- 新增 **11 条 Rust 单测**；不变量编号 **RC-L1**。

**现状**：`log.rs` 超过 1 MB 轮转一次，旧文件留成 `voice-notes.log.1` —— **只留一份**。

**动机**：复审台账里出现过一次「凭据进日志」的排查（RC-K6 的日志那半边补了两轮守卫）。
真要复现「某个时刻日志里写了什么」，**一份轮转文件往往不够**。

**改法**：轮转保留 3–5 份（`voice-notes.log.1` … `.5`），或加日期后缀。
注意体积上限 —— 用户反馈问题时会整份发出来，几十 MB 的日志没人看。

### BL-11 · 摸底 Linux 支持现状 ⬜

**现状**：CI 注释里明写「Rust 端在 Linux 上还没验证过（cpal 要 ALSA 头文件）」；
README 的 Linux 一节是「CI 不出 Linux 包，需要自己构建」。**Linux 是完全未验证的平台**。

**改法**：一次性摸底（`cargo check --target x86_64-unknown-linux-gnu` + ALSA 依赖 +
能否出包），把结论写进 README —— **哪怕结论是「不支持」**，也比现在「不知道」强。
不做就只是文档措辞，改了也不影响 macOS / Windows 用户。

### BL-12 · 经典脚本技术债的处置口径 ✅ 2026-11-24

**现状**：`i18n.js` / `select.js` 必须保持**经典脚本**（不能 import、不能加 `async`、
不能写成 `type="module"`），三条硬约束由 `check:i18n` 守着。`FRONTEND.md` 里写明了
每条约束背后的实测后果（界面直接挂 / 执行两遍 / `window.I18N` 被换实例）。

**判断**：**收益不足以支撑现在动它。** 改动会牵动「脚本加载顺序 = 决定成败」的历史坑，
而 `check:i18n` 已经把三条规则守住了。

**什么时候才做**：哪天真要上前端打包器 / TypeScript —— 那时整体重写前端模块系统更划算，
而不是在经典脚本上打补丁。

**这条的价值是**「记下判断依据，免得下次有人重新提一遍」。**2026-11-24 归档为「已核实不成立」**
—— 它不是待办，是一条**已经做完的决定**（决定 = 维持现状 + 写下依据）。

### BL-13 · 把 provider 的服务端时间戳接出来 ✅ 2026-11-28

**怎么发现的**：BL-6 立项时要求「把 `CLOUD.md` 那张终点偏长表（火山 1.28 s、阿里 1.71 s）
变成断言」。做完才发现**做不到** —— 那 1.28 / 1.71 s 是「服务端给的 `end` vs 本地轴终点」，
而生产路径**刻意不读** provider 时间戳：

- `CloudEvent::Final` 有 `start_ms` / `end_ms` 字段，但三家 provider 全都填 `None`；
- `CloudStreamingSession` 的句子时间**只由本地 16 kHz 时钟决定**（这是 `CLOUD.md` 的既有不变量，
  不是疏漏 —— provider 时间戳口径不一致，Realtime 干脆没有）；
- 所以 BL-6 的终点断言只能守本地轴那一侧（实测两家都 0.00 s，可 mutation 变红，
  但**守不了服务端偏长**，已在用例注释与 BL-6 条目里写明边界）。

**为什么值得做**：`CLOUD.md` 现在有**一条用户可见的已知偏差**（服务端断句让最后一句比本地轴多算
1.28 / 1.71 s），但**没有任何守卫**。将来谁改断句参数或换模型，偏差涨到 10 s 也没人红。

**改法**（三条路，先评估再选）：
- **A. 让 provider 把时间戳填出来**：`CloudEvent::Final` 的 `start_ms` / `end_ms` 现在三家都填
  `None` —— 填上就能在会话层比对。代价是动了生产结构，要处理两家口径不同、Realtime 没有时间戳，
  而且极易被后人误当成「可以用它来定句子时间」（那就破了`CLOUD.md` 的不变量）。
- **B. 单独一条测量用例**（不做成门禁）：真 key 跑一批，把偏差打出来并和设备基线比，超阈值就红。
  本质是 BL-6 现在那套，只是补上「读 provider 时间戳」这一步 —— 但读完还是得有地方放。
- **C. 绕开生产结构，测试里直接读原始 JSON（推荐）**：两家的响应里时间字段本来就有
  （火山 `result.utterances[].start_time` / `end_time`，阿里 `output.sentence.begin_time` / `end_time`），
  只是解析器没取。写一条**只读**测量：把服务端原始帧留在测试作用域里，直接拿 `end_time` 与
  本地轴终点比。**生产代码零改动**，也就不可能破坏「句子时间只认本地时钟」那条不变量。

**注意**：绝不能因此改动「句子时间以本地 16 kHz 时钟为准」这条不变量 —— provider 时间戳
只作**比对用**，不进 `Segment` 的时间。

**结果（2026-11-28，OpenSpec change `2026-11-28-provider-timestamps`）**：

- **选 A，路线 C 不可行**：两家的原始帧在 provider 自己的网络线程里解码后即丢弃，没有留存钩子；
  加测试钩子等于改 provider，复制一套协议客户端会漂移。设计见 change 的 design D1。
- **改了什么 / 在哪**：
  - `src-tauri/src/asr/cloud/volcengine.rs`：`map_response` 读 `utterances[].start_time/end_time`，随 `VolcengineEvent::Final` 填进 `CloudEvent::Final`。
  - `src-tauri/src/asr/cloud/aliyun.rs`：`Sentence` 加 `begin_ms/end_ms`（`sentence.begin_time/end_time`），`sentence_end` 定稿时填进 `Final`。
  - `src-tauri/src/asr/cloud.rs`：只改 `Final` 的字段 doc（写死「只用于测量与诊断，不参与句子时间」）。
  - `src-tauri/src/asr/cloud/quality.rs` / `quality/tests.rs`：只读捕获包装 `TimestampTap` + 测量用例 `server_endpoint_offset_stays_bounded` + 源码守卫 `session_never_reads_provider_timestamps`。
- **怎么验的**：真 key 跑 `cargo test --lib server_endpoint_offset_stays_bounded -- --nocapture --test-threads=1`，
  `zh.wav` + 1.5 s 静音，**火山差 +1.28 s、阿里差 +1.71 s**，与 `CLOUD.md` 表逐位一致；上界 3 s。
  mutation 自证两条：上界 3 → 1 s → 两家都红；会话层绑定 `end_ms` → 源码守卫红（均已恢复）。
- **哪些没验**：本轮本机没有 TTS 语料，`cloud_quality_does_not_regress` 与
  `last_sentence_end_tracks_the_local_audio_clock` 按设计跳过（打印了原因），CER 侧未重跑；
  `CLOUD.md` 表的「原音频」两行未重测；多句 fixture 的时间轴配对不在本条目范围。门禁不进 CI
  （真 key / 联网 / 计费）。

### BL-14 · 本地「一直在说话，却一直没有输出」 ✅ 2026-11-29（诊断 2026-11-28、阈值修复 2026-11-29）

**怎么发现的**：2026-11-28 用户实测 —— 手机外放短视频，音频里一直有人声，但流式模式的**实时行和结果框同时是空的**。

**机制（读代码得出，不是推断文档）**：本地两条路径都是「VAD 决定这段算不算话」，判成非语音就**不进识别器**：

- **流式**：`vad_is_speech` 为假时，音频只留最近 0.4 秒在 `preroll`（`record.rs` 的 `preroll_limit`），其余丢弃 → 没有 partial、没有句子。这条分支上原本**一条日志都没有**。
- **整段**：VAD 只在停顿（`min_silence_duration = 0.3 s`）时切段；`max_speech_duration` 不是硬切，只是把参数调严逼它找静音。连续说话找不到停顿 → 一句都不落，直到 `finish()` 的 `flush`。
- 而且整段原有的 `no_segment_warning` 在「VAD 正在攒」时**主动闭嘴**（`asr.rs`），恰恰在最该报的场景沉默。

**已完成（2026-11-28，OpenSpec change `2026-11-28-local-vad-diagnostics`）**：只加可观测性，**不改识别行为**。

- 流式：`gated_audio_warning(gated_seconds, peak)`（`record.rs`）—— 门控窗口内累计被拒时长与峰值，满 10 秒判定一次，命中记 WARN 并清零。
- 整段：`long_holding_warning(holding_seconds)`（`asr.rs`）—— `detector.detected()` 连续为真超过 60 秒记 WARN，记完把起点重置（不刷屏）。
- 两个判定都是纯函数，单测不依赖真模型；**mutation 自证**：阈值改成 1000 → 两条用例都红（已恢复）。
- `docs/TROUBLESHOOTING.md` 新增「一直在说话，但一句都不出」一节，写清两条日志怎么读。

**已完成（2026-11-29，OpenSpec change `2026-11-28-vad-sensitivity`）**：真实数字拿到了，落地的就是原来排最后的那条 —— **`threshold` 0.5 → 0.2**。

- 2026-11-28 真实采集（120 s，手机外放短视频，人声 + BGM）：threshold 0.5 只判出 23.3% 语音 / 171 字；0.2 为 41.2% / 288 字；不走 VAD 的裸识别 303 字 —— **识别器本身没问题，是 VAD 判错**。
- `threshold` 提成 `engine.rs` 的 `VAD_THRESHOLD`，整段 / 流式 / 云端门控共用同一份配置；其余 VAD 参数不动（`max_speech_duration` 仍按模式区分）。
- 语料回归：`tts-*` / `noisy-tts-*` 在 0.5 / 0.3 / 0.2 下 CER 无退化；`quality_gate` 整段 16.39% / 流式 43.28%，均在上限内。
- 探针：`mic_probe` 新增「不走 VAD 直接识别」对照与 `probe_vad_thresholds`（阈值扫描 + 语料扫描），跑法见 `HOW_TO_VERIFY.md`。
- 1.9.0 已覆盖发布（tag 指向含修复的提交）。

**未做（优先级下调）**：

1. **流式加「连续有声超时强制出句」**：唯一的兜底仍是 sherpa 的 `rule3 = 60 s`。阈值降低后实测场景已由 VAD 放行，暂不需要。
2. **整段加「连续有声超时强制切段」**：sherpa 的 VAD 没有「强制切」API，得自己维护本段缓冲；同上，暂不需要。
3. 若纯音乐段在 0.2 下出现幻觉文本，收紧 `min_speech_duration`（0.25 → 0.3~0.4）比把阈值调回去更精准 —— 等真实反馈再定。

**边界收窄（2026-11-28 第二次提交）**：云端客户端提交族（Realtime）也补上了同一条 `gated_audio_warning`（label 区分「云端」）；服务端断句族 `gated == false`、静音照上传，本来就不产生门控告警。

---

### BL-22 · 评估 MiMo-V2.6 云端 provider ⬜ 2026-11-28 调研

**调研结论（2026-11-28，未动代码）**：

- **本地接不进**：MiMo-V2.5-ASR 是 **Audio-LLM**（8 通道 RVQ tokenizer + 36 层 Qwen2，约
  7.5–8B 参数），**没有 ONNX 导出**，sherpa-onnx 的流式架构（transducer / paraformer /
  zipformer2CTC）装不下它；官方 demo 要 Python 3.12 + CUDA ≥ 12.0 + `flash-attn`；
  14.9 GB（F16）/ 4.2 GB（Q4_K）。而且**没有流式 API** —— 只有整段/文件转写。
  强行接会推翻项目的硬约束（纯 Rust、CPU、几百 MB、200 ms 流式）。
- **云端可以接**：小米有公开 API（国内 ¥0.5/小时、海外 $0.074/小时）。**但注意**：
  V2.5 系列 2026-10-14 起下线、自动切 **V2.6**（已过期）—— 真要接对接的是 V2.6 的 API，
  模型名与协议可能不同。
- **它的强项恰好是本项目的痛点**：中文方言（吴/粤/闽/川）、中英混说、**强噪音远场**、
  多说话人、原生标点。BL-14 的「外放 BGM + 人声」远场场景正是它的长处。

**改法**（若决定接）：先摸 V2.6 的 API 协议形态（是流式还是整段、断句在哪一侧），
再决定归到现有三家哪一档、是否需要新的 provider 抽象。参照 BL-6 的做法：**先拿真 key 跑一批
实测 CER**（跟本地基线比），不要只看宣传的 WER 数字。

**注意**：它是整段/文件转写，不是实时流式，和现有三家的「流式出字」能力不对等。
若只为「方言 + 嘈杂场景的识别质量」，也可以走现有「文件转写」路径用它的 API，
不一定非要进云端实时模式。

---

## 已核实不成立（别再提）

- **`mask_secret` 泄露比例** —— 已修（RC-K24，2026-11-20）：现在是头尾各露
  `min(4, 长度 / 4)`，守卫 `settings/cloud_tests.rs::mask_secret_never_reveals_more_than_half`
  覆盖 1/2/3/4/5/8/9/10/16/20/40 十一档。原「9 字符处从露 2 跳到露 8 = 89%」是修复前的现象。
- **`check:join` 没守住拼句规则** —— 守住了，且是逐条比对**判定结构**（不是子串），
  `check-join.test.mjs` 14 条变异测试。
- **界面检查的 mock 与真后端语义不一致** —— RC-K25 已对齐三条（空 key = 不改 /
  删活动项落点 / 未知 id 忽略），`check:contract` 另外查字段名。
  （**语义**漂移仍可能藏在别的字段上 —— 见 BL-1 的前置条件。）

---

## 相关文档

- 固定作业面（不变量 + 守卫，每轮复审从这里开始）：[REVIEW-CHECKLIST.md](REVIEW-CHECKLIST.md)
- 验证手段、基线、探针跑法：[HOW_TO_VERIFY.md](HOW_TO_VERIFY.md)
- 工程约定、模块边界、发布红线：[../AGENTS.md](../AGENTS.md)
