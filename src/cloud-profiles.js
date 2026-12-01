/* 云端连接列表、草稿编辑与操作后的焦点恢复 */
import { els, errorText, fmtError, state, t, toast } from './core.js'
import { confirmDialog, invoke, logEvent } from './tauri.js'
import { checkIcon, clearIcon, closeIcon, dotIcon, editIcon, iconAction, trashIcon } from './icons.js'

let cloudProviderSelect = null
let publishStatus

export function initCloudProfiles(onStatus) {
  publishStatus = onStatus
  cloudProviderSelect = UISelect.create(els.cloudProviderSelect, { onChange: cloudProviderChanged })
  cloudProviderSelect.setItems(cloudProviderItems(), activeCloudProvider())
  // 图标按钮：SVG 只在 icons.js 里写一份（HTML 里只放空按钮 + 可访问名称）。
  els.cloudSave.innerHTML = checkIcon()
  els.cloudCancel.innerHTML = closeIcon()
  // 清除凭据用橡皮擦（抹掉）：跟垃圾桶（删掉整条配置）分开。
  els.cloudClearKey.innerHTML = clearIcon()
  els.cloudSave.addEventListener('click', () => void saveCloudProfile())
  els.cloudCancel.addEventListener('click', () => closeCloudEditor())
  els.cloudClearKey.addEventListener('click', () => void clearCloudProfileKey())
  els.cloudAdd.addEventListener('click', () => openCloudEditor(null))
  // 列表里的三个动作：设为使用中 / 编辑 / 删除。
  // 「设为使用中」绑在整行上（点空白处也行）—— 事件委托取**最近**的
  // [data-action]：点在编辑/删除上就是那两个动作，不会顺带切换使用中。
  //
  // **mousedown 要拦下，但只拦「点击目标本身不可聚焦」的情形**：
  // 行内的名称 / 明细是按钮里的不可聚焦 div，mousedown 的默认行为会把
  // 焦点移到**点击目标**上 —— 那个目标不可聚焦，焦点就掉到 body
  // （WebKit 实测），键盘用户下一次 Tab 得从头开始。
  //
  // 判据是**点击目标**（event.target）而不是 action 元素：名称 div 的
  // 最近 action 祖先是 body 按钮（可聚焦），但**点击目标本身**是那个 div ——
  // 拦的是后者。点在按钮自己身上（编辑 / 删除图标）不拦：
  // 按钮该有的鼠标焦点不能被挡掉（原生对话框关掉后焦点才有落点）。
  els.cloudProfiles.addEventListener('mousedown', (event) => {
    const target = event.target
    if (!target || !target.closest?.('[data-action]')) return
    const tag = target.tagName
    if (tag === 'BUTTON' || tag === 'A' || tag === 'INPUT' || tag === 'TEXTAREA' || tag === 'SELECT') return
    event.preventDefault()
  })
  els.cloudProfiles.addEventListener('click', (event) => {
    const target = event.target.closest('[data-action]')
    if (!target) return
    const row = target.closest('[data-profile-id]')
    const id = row?.dataset.profileId
    if (!id) return
    if (target.dataset.action === 'activate') {
      void setActiveCloudProfile(id)
    } else if (target.dataset.action === 'edit') {
      const profile = state.status?.cloudProfiles?.find((item) => item.id === id)
      openCloudEditor(profile || null)
    } else if (target.dataset.action === 'delete') {
      void deleteCloudProfile(id)
    }
  })
}

/// 云端服务（provider）选项。
function cloudProviderItems() {
  return [
    { value: 'realtime', label: t('settings.cloudProviderRealtime') },
    { value: 'volcengine', label: t('settings.cloudProviderVolcengine') },
    { value: 'aliyun', label: t('settings.cloudProviderAliyun') },
  ]
}

/// 各家「模型 / 资源标识」的候选项。
///
/// **不让用户手打**：阿里的模型走白名单（填错直接报错），火山的资源标识
/// 填成模型 1.0 的 id 会握手 403 —— 手打很容易踩，踩了只有连不上时才看得见。
///
/// Realtime 的官方还有别的模型，所以它的候选项后面**允许手打**（datalist）。
const CLOUD_MODEL_OPTIONS = {
  realtime: ['gpt-live-transcribe'],
  aliyun: ['qwen-audio-3.1-asr-flash-streaming'],
  volcengine: ['volc.seadasr.sauc.duration', 'volc.seadasr.sauc.concurrent'],
}

/// 火山那一列叫「资源标识」，别家叫「模型」—— 同一个字段，按服务解释。
function cloudModelLabel(provider) {
  return provider === 'volcengine'
    ? t('settings.cloudResourceId')
    : t('settings.cloudModel')
}

/// 刷新模型候选项（换服务就换一批）。
function refreshCloudModelOptions(provider) {
  const options = CLOUD_MODEL_OPTIONS[provider] || []
  els.cloudModelOptions.replaceChildren(
    ...options.map((value) => {
      const option = document.createElement('option')
      option.value = value
      // 有的引擎的 datalist 只显示文本、不看 value —— 不写会显示成空白。
      option.textContent = value
      return option
    }),
  )
  els.cloudModelLabel.textContent = cloudModelLabel(provider)
}

/// 编辑区的状态：编辑哪条 / 当前选中的 provider。
///
/// provider 必须由编辑区自己持有：`UISelect.setItems` **不触发** `onChange`，
/// 程序换值是静默的 —— 列表重绘或切语言时若跟着「活动连接」走，
/// 保存时就会把正在编辑那条的 provider 悄悄改掉（RC-K22）。
///
/// **已有连接的服务商不可更改**：一条连接 = 一整套配置，换服务商就是换一套；
/// 已有连接换 provider 只会带来「旧密钥发给新端点」这类麻烦，所以界面直接
/// 锁住下拉 —— 要换服务商请删除这条后重新添加。新连接还没有已存凭据，
/// 换服务商不存在跨家沿用的问题。
let cloudEditor = null

/// 活动连接的 provider（没有就按默认走）。
function activeCloudProvider() {
  return state.status?.cloudProvider || 'realtime'
}

/// 打开编辑区（`profile` 为空 = 新增一条）。
function openCloudEditor(profile) {
  els.cloudEditor.classList.remove('hidden')
  const provider = profile?.provider || activeCloudProvider()
  cloudEditor = { profileId: profile?.id ?? null, provider }
  if (cloudProviderSelect && cloudProviderSelect.value !== provider) {
    cloudProviderSelect.setItems(cloudProviderItems(), provider)
  }
  // 已有连接：服务商只读（换服务商 = 删掉重加，见上面的注释）。
  cloudProviderSelect?.setDisabled(!!profile)
  refreshCloudModelOptions(provider)
  els.cloudLabel.value = profile?.label || ''
  els.cloudBaseUrl.value = profile?.baseUrl || ''
  // 凭据不回传前端 —— 留空表示「不改」（要清空就在编辑区里显式清）。
  els.cloudApiKey.value = ''
  els.cloudModel.value = profile?.model || ''
  // 「清除凭据」只对**已存凭据**的已有连接有意义。
  els.cloudClearKey.classList.toggle('hidden', !profile?.keyMask)
  placeEditor()
  const firstField = els.cloudEditor.querySelector('button:not(:disabled), input:not(:disabled)')
  firstField.focus()
}

/// provider 下拉变了（用户操作，`app.js` 的 `onChange` 转过来）。
///
/// 只会发生在**新增**连接时：换服务 = 换一套配置含义，
/// 地址 / 模型 / 输入框里的密钥都清掉、换模型候选项。
function cloudProviderChanged(value) {
  cloudEditor.provider = value
  els.cloudModel.value = ''
  els.cloudBaseUrl.value = ''
  els.cloudApiKey.value = ''
  refreshCloudModelOptions(value)
}

/// 编辑区放在**触发它的那一处下方**：改已有配置 → 就在那一行下面展开；
/// 新增 → 就在「＋ 添加配置」按钮上面展开。
///
/// 放在别处（列表统一在下方）的话，点完铅笔视线要来回找 —— 编辑的是哪一行？
function placeEditor() {
  const row = cloudRows.get(cloudEditor?.profileId)?.row
  if (row) {
    row.after(els.cloudEditor)
  } else {
    els.cloudAdd.before(els.cloudEditor)
  }
}

/// 收起编辑区。
function closeCloudEditor() {
  const trigger = cloudRows.get(cloudEditor?.profileId)?.edit ?? els.cloudAdd
  cloudEditor = null
  els.cloudEditor.classList.add('hidden')
  els.cloudApiKey.value = ''
  // 下次打开可能是「新增」—— 把只读状态复位。
  cloudProviderSelect?.setDisabled(false)
  placeEditor()
  trigger.focus()
}

/// 云端配置：连接列表 + 状态行。
///
/// 凭据不会回传前端 —— 列表里只显示**掩码**（按露出比例分档，见 `mask_secret`）。
export function renderCloudConfig(status) {
  els.cloudStatus.textContent = status.cloudConfigured
    ? t('settings.cloudConfigured')
    : t('settings.cloudNotConfigured')
  // 当前服务不支持请求级术语表时给出提示 —— 术语表是本地流式与云端
  // 共用的全局设置，只能提示，不能隐藏入口（藏了就顺手废掉本地流式的术语表）。
  els.cloudKeywordHint.textContent = status.cloudSupportsKeywords
    ? ''
    : t('settings.cloudNoKeywords')
  renderCloudProfiles(status)
  // 切语言时同步选项文案；打开的草稿始终使用自己的 provider。
  cloudProviderSelect?.setItems(cloudProviderItems(), cloudEditor?.provider ?? status.cloudProvider ?? 'realtime')
  if (cloudEditor) els.cloudModelLabel.textContent = cloudModelLabel(cloudEditor.provider)
}

/// 一行连接（掩码 + 服务 + 备注 + 「使用中」）。
///
/// 行元素**按 id 复用**：整表重建会把用户正在操作的那一行换掉 —— 焦点随之
/// 掉到 body，键盘用户下一次 Tab 得从头开始。复用的行只改内容，不换节点。
const cloudRows = new Map()

/// 造一行连接（掩码 + 服务 + 备注 + 「使用中」）。
function createProfileRow(profile, status) {
  const row = document.createElement('div')
  row.className = 'cloud-profile'
  row.dataset.profileId = profile.id
  // 点整行 = 设为使用中（图标上的动作由更近的 [data-action] 接走）。
  row.dataset.action = 'activate'

  // 状态点：纯指示（实心 = 使用中），不可点 —— 设为使用中是「点整行」做的。
  const mark = document.createElement('span')
  mark.className = 'cloud-profile-mark'
  mark.setAttribute('aria-hidden', 'true')
  row.appendChild(mark)

  // 名称 + 明细做成按钮：鼠标点整行都行，键盘也能 Tab 到这里按回车。
  const body = document.createElement('button')
  body.type = 'button'
  body.className = 'cloud-profile-body'
  body.dataset.action = 'activate'
  const name = document.createElement('div')
  name.className = 'cloud-profile-name'
  const detail = document.createElement('div')
  detail.className = 'muted small'
  body.append(name, detail)
  row.appendChild(body)

  // 「使用中」徽章：**一直存在**，用的时候才显示。
  // 增删节点会让落在行里的焦点丢失，所以徽章改成显隐而不是加删。
  const badge = document.createElement('span')
  badge.className = 'cloud-profile-badge hidden'
  row.appendChild(badge)

  const actions = document.createElement('div')
  actions.className = 'cloud-profile-actions'
  const edit = iconAction(t('settings.cloudEdit'), editIcon())
  edit.dataset.action = 'edit'
  const remove = iconAction(t('settings.cloudDelete'), trashIcon())
  remove.dataset.action = 'delete'
  actions.append(edit, remove)
  row.appendChild(actions)

  const entry = { row, mark, body, name, detail, badge, edit, remove }
  cloudRows.set(profile.id, entry)
  updateProfileRow(entry, profile, status)
  return entry
}

/// 刷新一行的内容（掩码、服务名、「使用中」徽章、按钮提示）。
///
/// 文案随语言变，所以每次渲染都要重刷 —— 但**不换节点**，
/// 焦点留在原处。
function updateProfileRow(entry, profile, status) {
  const active = profile.id === status.cloudActiveProfile
  entry.row.classList.toggle('active', active)
  entry.mark.innerHTML = dotIcon(active)
  entry.body.title = t('settings.cloudUseThis')
  entry.name.textContent = profile.label || profile.provider
  // 掩码 + 服务名（凭据明文永远不回传前端）。
  entry.detail.textContent = [profile.keyMask, cloudProviderLabel(profile.provider)]
    .filter(Boolean)
    .join(' · ')
  entry.badge.textContent = t('settings.cloudInUse')
  entry.badge.classList.toggle('hidden', !active)
  entry.edit.title = t('settings.cloudEdit')
  entry.edit.setAttribute('aria-label', t('settings.cloudEdit'))
  entry.remove.title = t('settings.cloudDelete')
  entry.remove.setAttribute('aria-label', t('settings.cloudDelete'))
}

/// 渲染连接列表。
///
/// **行按 id 复用**：换掉的只有内容，节点还在 —— 焦点不丢（RC-E9）。
/// 编辑区同样不被搬动（RC-K23）：它在列表里就留在被编辑那行下面，
/// 不在列表里（新增一条时）就留在外面。
function renderCloudProfiles(status) {
  const profiles = status.cloudProfiles || []
  const editor = els.cloudEditor
  const rows = profiles.map((profile) => {
    const existing = cloudRows.get(profile.id)
    if (existing) {
      updateProfileRow(existing, profile, status)
      return existing.row
    }
    return createProfileRow(profile, status).row
  })
  // 已经删掉的连接：把它的行从 DOM 和缓存里一起清掉。
  for (const [id, entry] of [...cloudRows]) {
    if (!profiles.some((profile) => profile.id === id)) {
      entry.row.remove()
      cloudRows.delete(id)
    }
  }
  // 目标顺序：编辑区在被编辑的那一行后面（它在列表里时），其余按连接顺序。
  const index = profiles.findIndex((profile) => profile.id === cloudEditor?.profileId)
  const editorInside = editor.parentElement === els.cloudProfiles
  let desired = rows
  if (editorInside) {
    if (index < 0) {
      // 正在编辑的那条被删了：
      // 编辑区**节点本身不动**（它马上就要被 closeCloudEditor 移出列表，
      // 这一帧里搬它等于白搬一次 —— 移动 DOM 节点会丢焦点），
      // 其余行按顺序排在它**后面**。
      desired = [editor, ...rows]
    } else {
      desired = [...rows.slice(0, index + 1), editor, ...rows.slice(index + 1)]
    }
  }
  syncRowOrder(els.cloudProfiles, desired)
}

/// 把容器里的节点按目标顺序摆好 —— **已经在位的节点不动**。
///
/// 移动 DOM 节点会让落在它里面的焦点丢失（WebKit 实测），所以只在
/// 顺序真的变了时才动。
///
/// 从后往前摆：每个节点只要不是「正好在 anchor 前面」就插过去。
/// 已经在容器里的节点 `nextSibling` 可能与 anchor 相同 —— 那是「已在位」；
/// 不在容器里的节点 `nextSibling` 是 null，要靠 `parentElement` 区分，
/// 否则新行会被当成已在位而永远插不进去。
function syncRowOrder(container, desired) {
  let anchor = null
  for (let i = desired.length - 1; i >= 0; i -= 1) {
    const node = desired[i]
    const inPlace = node.parentElement === container && node.nextSibling === anchor
    if (!inPlace) container.insertBefore(node, anchor)
    anchor = node
  }
}

/// provider 的显示名（列表里用）。
function cloudProviderLabel(provider) {
  const found = cloudProviderItems().find((item) => item.value === provider)
  return found ? found.label : provider
}

/// 破坏性操作前的确认框（删除 / 清除凭据）。
///
/// 确认框打不开时**当作没同意** —— 破坏性操作保守放弃，比误删强。
/// 但也不能静默：原因写进日志，界面那条操作就是「没发生」。
async function confirmDestructive(message, title) {
  try {
    return await confirmDialog(message, { title, kind: 'warning' })
  } catch (error) {
    logEvent('ERROR', `确认框打开失败: ${errorText(error)}`)
    return false
  }
}

/// 保存（新增或改）一条连接。
///
/// 凭据不会回传前端，所以密钥框留空 = 不改；要清空走「清除凭据」按钮
/// （`clearCloudProfileKey`）—— 空串与「没改」在前端分不开。
///
/// 已有连接的服务商在界面上是只读的（换服务商 = 删掉重加），所以这里
/// 不会出现「换了 provider 但没填新密钥」的情况；后端 `upsert_cloud_profile`
/// 仍留了兜底（provider 变了且没给新凭据 → 清空），防别的调用方绕过去。
async function saveCloudProfile() {
  const editor = cloudEditor
  if (!editor || els.cloudSave.disabled) return
  const saveHadFocus = document.activeElement === els.cloudSave
  els.cloudSave.disabled = true
  const typed = els.cloudApiKey.value.trim()
  try {
    const status = await invoke('save_cloud_profile', {
      id: editor.profileId,
      label: els.cloudLabel.value.trim(),
      baseUrl: els.cloudBaseUrl.value.trim(),
      apiKey: typed ? typed : undefined,
      model: els.cloudModel.value.trim(),
      provider: editor.provider,
    })
    publishStatus(status)
    // 等待期间可能已取消，或打开了另一份草稿。
    if (cloudEditor === editor) closeCloudEditor()
    toast(t('settings.cloudSaved'))
  } catch (error) {
    toast(fmtError(error), 'error')
  } finally {
    els.cloudSave.disabled = false
    if (cloudEditor === editor && saveHadFocus && document.activeElement === document.body) {
      els.cloudSave.focus()
    }
  }
}

/// 清掉一条连接的凭据（地址 / 模型 / 备注都不动）。
///
/// 凭据明文不回传前端 → 界面没法「读出来再改」，只能显式清。
async function clearCloudProfileKey() {
  const editor = cloudEditor
  const id = editor?.profileId
  if (!id) return
  // 凭据明文不回传 → 清除后找不回来，跟删配置一样要问一句。
  const ok = await confirmDestructive(
    t('settings.cloudClearKeyConfirm'),
    t('settings.cloudClearKey'),
  )
  if (!ok) return
  try {
    const status = await invoke('clear_cloud_profile_key', { id })
    publishStatus(status)
    if (cloudEditor === editor) closeCloudEditor()
    toast(t('settings.cloudKeyCleared'))
  } catch (error) {
    toast(fmtError(error), 'error')
  }
}

/// 删一条连接。
async function deleteCloudProfile(id) {
  // 删掉就找不回来了（凭据明文永不回传）→ 删之前问一句。
  const profile = state.status?.cloudProfiles?.find((item) => item.id === id)
  const name = profile?.label || profile?.provider || ''
  const ok = await confirmDestructive(
    t('settings.cloudDeleteConfirm', { name }),
    t('settings.cloudDelete'),
  )
  if (!ok) return
  try {
    const status = await invoke('delete_cloud_profile', { id })
    publishStatus(status)
    if (cloudEditor?.profileId === id) closeCloudEditor()
    toast(t('settings.cloudProfileDeleted'))
  } catch (error) {
    toast(fmtError(error), 'error')
  }
}

/// 指定正在使用的那条连接（转写时用它）。
async function setActiveCloudProfile(id) {
  try {
    const status = await invoke('set_active_cloud_profile', { id })
    publishStatus(status)
  } catch (error) {
    toast(fmtError(error), 'error')
  }
}
