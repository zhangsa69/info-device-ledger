const $ = (s, r = document) => r.querySelector(s);
const $$ = (s, r = document) => [...r.querySelectorAll(s)];
const esc = (s) => String(s ?? '').replace(/[&<>"']/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }[c]));

let SCHEMA = { fields: [], statuses: [] };
let LOGS = { page: 1, size: 100, total: 0 };
let AUTH = false;
let PICKED = null;
let OPTIONS = { os_version: [], types: [], depts: [], locations: [] };

const AM = { create: '新增', update: '修改', delete: '删除', import: '导入', import_batch: '导入批次' };

async function api(path, opts = {}) {
  const res = await fetch('api/' + path, { credentials: 'same-origin', ...opts });
  if (res.status === 401) { showLogin(); throw new Error('未登录'); }
  const ct = res.headers.get('content-type') || '';
  const data = ct.includes('json') ? await res.json() : await res.text();
  if (!res.ok) throw new Error((data && data.detail) || data || ('HTTP ' + res.status));
  return data;
}

function toast(msg, ms = 2600) {
  const t = $('#toast'); t.textContent = msg; t.classList.add('show');
  clearTimeout(t._t); t._t = setTimeout(() => t.classList.remove('show'), ms);
}

function showLogin() {
  AUTH = false;
  const app = $('#app'); if (app) app.classList.add('hidden');
  const login = $('#login');
  if (login) login.classList.remove('hidden');
  else location.reload();          // 会话过期且登录层已移除时，直接重载
}

/* ---------------- 登录 ---------------- */
$('#loginForm').addEventListener('submit', async (e) => {
  e.preventDefault();
  const f = e.target;
  $('#loginErr').textContent = '';
  try {
    const r = await api('login', {
      method: 'POST', headers: { 'content-type': 'application/json' },
      body: JSON.stringify({ username: f.username.value.trim(), password: f.password.value })
    });
    await boot(r.user);
  } catch (err) { $('#loginErr').textContent = err.message; }
});
$('#btnLogout').addEventListener('click', async () => {
  try { await api('logout', { method: 'POST' }); } catch (e) { }
  showLogin();
});

async function boot(user) {
  const login = document.querySelector('#login');
  if (login) login.remove();          // 登录后直接移除，避免残留层影响布局
  $('#app').classList.remove('hidden');
  $('#who').textContent = user + ' · 管理员';
  AUTH = true;
  SCHEMA = await api('schema');
  fillSelect($('#sStatus'), SCHEMA.statuses, '');
  await loadOptions();
  route();
}

async function loadOptions() {
  try {
    OPTIONS = await api('options');
    fillSelect($('#sOs'), OPTIONS.os_version || [], $('#sOs').value);
    fillSelect($('#sLoc'), OPTIONS.locations || [], $('#sLoc').value);
  } catch (e) { }
}

function fillSelect(sel, items, keep) {
  if (!sel) return;
  const cur = keep !== undefined ? keep : sel.value;
  const first = sel.options[0].outerHTML;
  sel.innerHTML = first + items.map((v) => `<option value="${esc(v)}">${esc(v)}</option>`).join('');
  sel.value = items.includes(cur) ? cur : '';
}

/* ---------------- 路由 ---------------- */
function route() {
  if (!AUTH) return;
  const page = (location.hash.replace('#/', '') || 'query').split('?')[0];
  $$('.page').forEach((p) => p.classList.add('hidden'));
  $$('.side nav a').forEach((a) => a.classList.toggle('active', a.dataset.page === page));
  const el = $('#page-' + page);
  if (!el) { location.hash = '#/query'; return; }
  el.classList.remove('hidden');
  if (page === 'query') loadQuery();
  if (page === 'stats') loadStats();
  if (page === 'logs') loadLogs();
}
window.addEventListener('hashchange', route);

/* ---------------- 设备查询与变更 ---------------- */
const QMETA = {
  code: { t: '固资编号查询', ph: '输入固资编号，如 1003323', tip: '支持模糊匹配' },
  sn: { t: '序列号查询', ph: '输入主机 SN 或显示器 SN', tip: '主机与显示器序列号都会匹配' },
  owner: { t: '使用人查询', ph: '输入使用人姓名', tip: '' },
  receiver: { t: '领用人查询', ph: '输入领用人姓名', tip: '' }
};
let Q = { key: '', val: '', page: 1, size: 24, total: 0, items: [], ran: false };

function qParams() {
  const p = new URLSearchParams();
  if (Q.key && Q.val) p.set(Q.key, Q.val);
  return p;
}

function resetResults(msg) {
  $('#resultCards').innerHTML = '';
  $('#queryCount').textContent = msg || '选择一种查询方式';
  $('#pageInfo').textContent = '';
  $('#prev').disabled = true;
  $('#next').disabled = true;
}

function showModes() {
  Q = { key: '', val: '', page: 1, size: 24, total: 0, items: [], ran: false };
  $('#resultOverlay').classList.add('hidden');
  $('#qInput').classList.add('hidden');
  $('#qModes').classList.remove('hidden');
  $$('.mode-btn').forEach((b) => b.classList.remove('active'));
  resetResults();
}

function openMode(key) {
  const m = QMETA[key];
  Q = { key, val: '', page: 1, size: 24, total: 0, items: [], ran: false };
  $('#qModes').classList.add('hidden');
  $('#qInput').classList.remove('hidden');
  $('#qTitle').textContent = m.t;
  $('#qValue').value = '';
  $('#qValue').placeholder = m.ph;
  $('#qTip').textContent = m.tip || '';
  $('#qValue').focus();
  resetResults('输入' + m.t.replace('查询', '') + '后点查询');
}

async function loadQuery() {
  if (!Q.ran) return;
  const p = qParams();
  p.set('page', Q.page); p.set('size', Q.size);
  const d = await api('devices?' + p.toString());
  Q.total = d.total; Q.items = d.items;
  const label = QMETA[Q.key].t.replace('查询', '');
  const box = $('#resultCards');
  if (!d.items.length) {
    box.innerHTML = `<p class="empty">没有查到设备（${esc(label)}：${esc(Q.val)}）。</p>`;
  } else {
    box.innerHTML = d.items.map(cardHTML).join('');
    $$('#resultCards .dev-card').forEach((el) => {
      const dev = Q.items.find((x) => String(x.id) === el.dataset.id);
      el.querySelector('.edit').onclick = (e) => { e.stopPropagation(); openForm(dev); };
    });
  }
  const pages = Math.max(1, Math.ceil(d.total / Q.size));
  $('#resTitle').textContent = '查询结果';
  $('#resSub').textContent = `${label}「${Q.val}」 · 命中 ${d.total} 台`;
  $('#queryCount').textContent = `${label}「${Q.val}」命中 ${d.total} 台`;
  $('#pageInfo').textContent = `第 ${Q.page}/${pages} 页`;
  $('#prev').disabled = Q.page <= 1;
  $('#next').disabled = Q.page >= pages;
  $('#prev').classList.toggle('hidden', pages <= 1);
  $('#next').classList.toggle('hidden', pages <= 1);
  $('#resultOverlay').classList.remove('hidden');
}

function cardHTML(dev) {
  const rows = SCHEMA.fields.filter((f) => f.key !== 'code' && f.key !== 'status').map((f) => {
    let v = dev[f.key];
    if (f.key === 'status') v = `<span class="tag ${esc(dev.status)}">${esc(dev.status || '—')}</span>`;
    else v = v === '' || v == null ? '<span class="muted">—</span>' : esc(v);
    return `<div class="df"><span>${esc(f.label)}</span><b>${v}</b></div>`;
  }).join('');
  return `<article class="dev-card" data-id="${dev.id}">
    <header>
      <div class="dc-title"><span class="dc-code">${esc(dev.code)}</span>
        <span class="tag ${esc(dev.status)}">${esc(dev.status || '未填写')}</span></div>
      <button class="btn sm soft-red edit">修改</button>
    </header>
    <div class="dev-fields">${rows}</div>
    <footer>最后修改 ${esc(dev.updated_at || '—')} · ${esc(dev.updated_by || '')}</footer>
  </article>`;
}

function runQuery() {
  const val = $('#qValue').value.trim();
  if (!val) { toast('请输入' + QMETA[Q.key].t.replace('查询', '')); return; }
  Q.val = val; Q.page = 1; Q.ran = true;
  loadQuery();
}

$$('.mode-btn').forEach((btn) => { btn.onclick = () => openMode(btn.dataset.key); });
$('#qBack').onclick = showModes;
$('#resClose').onclick = $('#resDone').onclick = () => $('#resultOverlay').classList.add('hidden');
$('#qGo').onclick = runQuery;
$('#qValue').addEventListener('keydown', (e) => { if (e.key === 'Enter') runQuery(); });
$('#prev').onclick = () => { if (Q.page > 1) { Q.page--; loadQuery(); } };
$('#next').onclick = () => { Q.page++; loadQuery(); };

/* ---------------- 编辑 ---------------- */
let EDIT = { id: null };

function openForm(dev) {
  EDIT = { id: dev ? dev.id : null };
  $('#modalTitle').textContent = dev ? `修改设备 ${dev.code}` : '新建设备';
  const core = SCHEMA.fields.map((f) => {
    const v = dev ? (dev[f.key] ?? '') : '';
    if (f.type === 'enum') {
      return `<label class="f">${esc(f.label)}<select name="${f.key}">
        <option value="">未填写</option>
        ${SCHEMA.statuses.map((s) => `<option ${s === v ? 'selected' : ''}>${esc(s)}</option>`).join('')}</select></label>`;
    }
    const type = f.type === 'date' ? 'date' : 'text';
    const extra = f.key === 'os_version' ? 'list="osList" placeholder="可从下拉选，也可直接输入"' : (f.key === 'code' ? 'placeholder="唯一，导入时按此匹配"' : '');
    return `<label class="f ${['note', 'location'].includes(f.key) ? 'full' : ''}">${esc(f.label)}${f.required ? ' *' : ''}
      <input name="${f.key}" type="${type}" value="${esc(v)}" ${extra}></label>`;
  }).join('');
  $('#formFields').innerHTML = `<div class="form-grid">${core}</div>
    <datalist id="osList">${(OPTIONS.os_version || []).map((v) => `<option value="${esc(v)}">`).join('')}</datalist>`;
  $('#modal').classList.remove('hidden');
}

$('#modalSave').addEventListener('click', async () => {
  const btn = $('#modalSave'); btn.disabled = true;
  try {
    const payload = {};
    $$('#formFields [name]').forEach((el) => { payload[el.name] = el.value; });
    if (!payload.code) throw new Error('固资编号为必填');
    if (EDIT.id) await api('devices/' + EDIT.id, {
      method: 'PATCH', headers: { 'content-type': 'application/json' }, body: JSON.stringify(payload)
    });
    else await api('devices', {
      method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify(payload)
    });
    $('#modal').classList.add('hidden');
    toast(EDIT.id ? '已保存，变更已记入日志' : '已新增');
    await loadOptions();
    loadQuery();
    if (!$('#page-stats').classList.contains('hidden')) loadStats();
  } catch (e) { alert(e.message); }
  finally { btn.disabled = false; }
});
$('#modalClose').onclick = $('#modalCancel').onclick = () => $('#modal').classList.add('hidden');
$('#btnAdd').onclick = () => openForm(null);

/* ---------------- 导入 / 导出 ---------------- */
$('#btnImport').onclick = openImport;

function openImport() {
  PICKED = null;
  $('#fileInput').value = '';
  $('#pickedFile').textContent = '';
  $('#importStart').disabled = true;
  $('input[name=imode][value=add]').checked = true;
  $('#importModal').classList.remove('hidden');
}
$('#importClose').onclick = $('#importCancel').onclick = () => $('#importModal').classList.add('hidden');
$('#btnPick').onclick = () => $('#fileInput').click();
$('#fileInput').addEventListener('change', (e) => {
  PICKED = e.target.files[0] || null;
  $('#pickedFile').textContent = PICKED ? `已选择：${PICKED.name}（${(PICKED.size / 1024).toFixed(0)} KB）` : '';
  $('#importStart').disabled = !PICKED;
});

$('#importStart').onclick = async () => {
  if (!PICKED) return;
  const mode = $('input[name=imode]:checked').value;
  const btn = $('#importStart'); btn.disabled = true; btn.textContent = '导入中…';
  const fd = new FormData();
  fd.append('file', PICKED);
  fd.append('mode', mode);
  try {
    const r = await api('import', { method: 'POST', body: fd });
    let msg = `导入完成（${mode === 'add' ? '仅新增' : '覆盖更新'}）\n新增 ${r.created}，更新 ${r.updated}，无变化 ${r.unchanged}，跳过 ${r.skipped}`;
    if (r.errors?.length) msg += `\n\n未导入 ${r.errors.length} 行，前几条：\n` + r.errors.slice(0, 10).join('\n');
    alert(msg);
    $('#importModal').classList.add('hidden');
    await loadOptions();
    if (Q.ran) { Q.page = 1; await loadQuery(); }
  } catch (err) { alert('导入失败：' + err.message); }
  finally { btn.disabled = false; btn.textContent = '开始导入'; }
};
$('#btnExportX').onclick = () => { location.href = 'api/export.xlsx?' + qParams().toString(); };

/* ---------------- 条件筛选统计 ---------------- */
function statsParams() {
  return new URLSearchParams({
    type: $('#sType').value, status: $('#sStatus').value, dept: $('#sDept').value,
    line: $('#sLine').value, location: $('#sLoc').value.trim(), os_version: $('#sOs').value,
    d1: $('#sD1').value, d2: $('#sD2').value, date_field: 'arrival_date'
  });
}

function bars(el, arr) {
  const max = Math.max(1, ...arr.map((x) => x.n));
  el.innerHTML = arr && arr.length ? arr.map((x) => `<div class="bar">
    <span class="n" title="${esc(x.name)}">${esc(x.name)}</span>
    <span class="t"><i style="width:${(x.n / max) * 100}%"></i></span>
    <span class="v">${x.n}</span></div>`).join('') : '<p class="muted">暂无数据</p>';
}

async function loadStats() {
  const s = await api('stats?' + statsParams().toString());
  fillSelect($('#sType'), (s.by_type || []).map((x) => x.name).filter((x) => x !== '未填写'), $('#sType').value);
  fillSelect($('#sDept'), (s.by_dept || []).map((x) => x.name).filter((x) => x !== '未分配'), $('#sDept').value);
  fillSelect($('#sLine'), (s.by_line || []).map((x) => x.name).filter((x) => x !== '未填写'), $('#sLine').value);

  const k = s.kpi || {};
  const card = (name, v, sub) => `<div class="card"><div class="k">${name}</div><div class="v">${v}</div><div class="s">${sub || ''}</div></div>`;
  $('#statCards').innerHTML = [
    card('筛选结果', s.total, '台设备'),
    card('在用', k.in_use || 0, `闲置 ${k.idle || 0} · 维修 ${k.repair || 0} · 报废 ${k.scrap || 0}`),
    card('未登记领用人', k.unassigned || 0, '领用人为空'),
    card('未登记显示器', k.no_monitor || 0, '型号与 SN 均空'),
    card('近 30 天变更', s.changes, '条字段级记录'),
  ].join('');
  bars($('#chartStatus'), Object.entries(s.by_status || {}).map(([name, n]) => ({ name, n })));
  bars($('#chartType'), s.by_type || []);
  bars($('#chartOs'), s.by_os || []);
  bars($('#chartDept'), s.by_dept || []);
  bars($('#chartLine'), s.by_line || []);
  bars($('#chartLoc'), s.by_location || []);
  bars($('#chartYear'), s.by_year || []);
  $('#statsHint').textContent = `数据截至 ${s.today} · 以下均为当前筛选条件下的结果`;
  $('#statsFilterHint').textContent = `命中 ${s.total} 台`;
}
$('#btnStatsRun').onclick = loadStats;
$('#btnStatsReset').onclick = () => {
  ['sType', 'sStatus', 'sDept', 'sLine', 'sLoc', 'sOs', 'sD1', 'sD2'].forEach((id) => { $('#' + id).value = ''; });
  loadStats();
};
['sType', 'sStatus', 'sDept', 'sLine', 'sLoc', 'sOs', 'sD1', 'sD2'].forEach((id) => $('#' + id).addEventListener('change', loadStats));
$('#btnStatsExport').onclick = () => { location.href = 'api/export.xlsx?' + statsParams().toString(); };

/* ---------------- 变更日志 ---------------- */
async function loadLogs() {
  const p = new URLSearchParams({
    q: $('#lq').value.trim(), action: $('#lAction').value, d1: $('#ld1').value, d2: $('#ld2').value,
    page: LOGS.page, size: LOGS.size
  });
  const d = await api('logs?' + p.toString());
  LOGS.total = d.total;
  const sel = $('#lAction'); const cur = sel.value;
  sel.innerHTML = '<option value="">全部操作</option>' + d.actions.map((a) => `<option value="${esc(a)}">${esc(AM[a] || a)}</option>`).join('');
  sel.value = cur;
  $('#tblLogs tbody').innerHTML = d.items.map((l) => `<tr>
    <td>${esc(l.ts)}</td><td>${esc(AM[l.action] || l.action)}</td><td>${esc(l.device_code || '—')}</td>
    <td>${esc(l.device_sn || '—')}</td><td>${esc(l.device_name || '—')}</td><td>${esc(l.field_label || '—')}</td>
    <td class="wrap" style="color:#a04a4a">${esc(l.old_value || '')}</td>
    <td class="wrap" style="color:#0f7a45">${esc(l.new_value || '')}</td>
    <td class="wrap">${esc(l.detail || '')}</td><td>${esc(l.operator)}</td></tr>`).join('')
    || '<tr><td colspan="10" class="muted" style="text-align:center;padding:30px">无记录</td></tr>';
  const pages = Math.max(1, Math.ceil(d.total / LOGS.size));
  $('#logPageInfo').textContent = `共 ${d.total} 条 · 第 ${LOGS.page}/${pages} 页`;
  $('#logHint').textContent = '仅记录设备的新增、修改、删除、导入，逐字段留痕并带设备序列号';
  $('#lPrev').disabled = LOGS.page <= 1;
  $('#lNext').disabled = LOGS.page >= pages;
}
$('#btnLogSearch').onclick = () => { LOGS.page = 1; loadLogs(); };
$('#lq').addEventListener('keydown', (e) => { if (e.key === 'Enter') { LOGS.page = 1; loadLogs(); } });
$('#lAction').addEventListener('change', () => { LOGS.page = 1; loadLogs(); });
$('#lPrev').onclick = () => { if (LOGS.page > 1) { LOGS.page--; loadLogs(); } };
$('#lNext').onclick = () => { LOGS.page++; loadLogs(); };
$('#btnLogExport').onclick = () => {
  const p = new URLSearchParams({ q: $('#lq').value.trim(), action: $('#lAction').value, d1: $('#ld1').value, d2: $('#ld2').value });
  location.href = 'api/logs.csv?' + p.toString();
};

/* ---------------- 启动 ---------------- */
(async () => {
  try {
    const me = await api('me');
    await boot(me.user);
  } catch (e) { showLogin(); }
})();
