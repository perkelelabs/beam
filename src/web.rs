use crate::json::escape_json_str;

pub const ICON_SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 128 128">
  <defs>
    <linearGradient id="bg" x1="0" y1="0" x2="1" y2="1">
      <stop offset="0%" stop-color="#0A84FF"/>
      <stop offset="100%" stop-color="#0055D4"/>
    </linearGradient>
  </defs>
  <rect width="128" height="128" rx="30" fill="url(#bg)"/>
  <g fill="none" stroke="#FFFFFF" stroke-linecap="round" stroke-width="8">
    <path d="M 28 48 A 46 46 0 0 1 100 48" opacity="0.45"/>
    <path d="M 41 61 A 29 29 0 0 1 87 61" opacity="0.78"/>
  </g>
  <path d="M 64 103 L 64 68 M 48 84 L 64 67 L 80 84" fill="none" stroke="#FFFFFF" stroke-width="9" stroke-linecap="round" stroke-linejoin="round"/>
</svg>
"##;

pub fn render_index_html(
    host_label: &str,
    shortcut_url: &str,
    token: &str,
    save_dir: &str,
) -> String {
    let host_esc = html_escape(host_label);
    let url_esc = html_escape(shortcut_url);
    let save_dir_esc = html_escape(save_dir);
    let token_js = escape_json_str(token);
    let shortcut_url_js = escape_json_str(shortcut_url);

    format!(
        r##"<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1, viewport-fit=cover">
<meta name="apple-mobile-web-app-capable" content="yes">
<meta name="apple-mobile-web-app-status-bar-style" content="black-translucent">
<meta name="apple-mobile-web-app-title" content="Beam">
<link rel="icon" type="image/svg+xml" href="/icon.svg">
<link rel="apple-touch-icon" href="/icon.svg">
<title>Beam - {host_esc}</title>
<style>
:root {{
  color-scheme: light dark;
  --bg: #f3f5f8;
  --card: #ffffff;
  --card-2: #edf1f7;
  --text: #111827;
  --muted: #667085;
  --accent: #0a84ff;
  --accent-2: #0066d6;
  --ok: #16a34a;
  --err: #dc2626;
  --border: rgba(15, 23, 42, 0.09);
  --shadow: 0 8px 28px rgba(15, 23, 42, 0.07);
}}
@media (prefers-color-scheme: dark) {{
  :root {{
    --bg: #0c0e14;
    --card: #161a24;
    --card-2: #1f2533;
    --text: #f3f6fb;
    --muted: #98a2b3;
    --accent: #3b9eff;
    --accent-2: #1b82f2;
    --ok: #22c55e;
    --err: #f87171;
    --border: rgba(255, 255, 255, 0.08);
    --shadow: 0 12px 32px rgba(0, 0, 0, 0.42);
  }}
}}
* {{ box-sizing: border-box; -webkit-tap-highlight-color: transparent; }}
body {{
  margin: 0;
  font-family: -apple-system, BlinkMacSystemFont, "SF Pro Display", "Segoe UI", system-ui, sans-serif;
  background: var(--bg);
  color: var(--text);
  padding: max(18px, env(safe-area-inset-top)) 16px max(28px, env(safe-area-inset-bottom));
}}
.wrap {{
  max-width: 540px;
  margin: 0 auto;
  display: flex;
  flex-direction: column;
  gap: 14px;
}}
header {{
  display: flex;
  align-items: center;
  justify-content: space-between;
  padding: 2px 4px;
}}
.brand {{
  display: flex;
  align-items: center;
  gap: 12px;
}}
.brand img {{
  width: 40px;
  height: 40px;
  border-radius: 11px;
  box-shadow: 0 4px 12px rgba(10, 132, 255, 0.32);
}}
.brand h1 {{
  font-size: 20px;
  font-weight: 700;
  margin: 0;
  letter-spacing: -0.02em;
}}
.brand p {{
  margin: 2px 0 0;
  font-size: 13px;
  color: var(--muted);
}}
.pill {{
  display: inline-flex;
  align-items: center;
  gap: 6px;
  padding: 5px 10px;
  border-radius: 999px;
  font-size: 12px;
  font-weight: 600;
  background: var(--card);
  border: 1px solid var(--border);
  color: var(--muted);
}}
.dot {{
  width: 8px;
  height: 8px;
  border-radius: 50%;
  background: var(--ok);
}}
.card {{
  background: var(--card);
  border: 1px solid var(--border);
  border-radius: 20px;
  padding: 16px;
  box-shadow: var(--shadow);
}}
.dropzone {{
  position: relative;
  display: flex;
  flex-direction: column;
  align-items: center;
  justify-content: center;
  text-align: center;
  gap: 10px;
  padding: 30px 18px;
  border-radius: 16px;
  border: 2px dashed rgba(10, 132, 255, 0.42);
  background: linear-gradient(180deg, rgba(10, 132, 255, 0.08), rgba(10, 132, 255, 0.02));
  cursor: pointer;
  transition: transform 0.14s ease, border-color 0.14s ease, background 0.14s ease;
}}
.dropzone.active {{
  transform: scale(0.99);
  border-color: var(--accent);
  background: rgba(10, 132, 255, 0.14);
}}
.dropzone input[type="file"] {{
  position: absolute;
  inset: 0;
  opacity: 0;
  cursor: pointer;
  width: 100%;
  height: 100%;
}}
.drop-icon {{
  width: 52px;
  height: 52px;
  border-radius: 16px;
  background: var(--accent);
  color: #fff;
  display: grid;
  place-items: center;
  font-size: 26px;
  font-weight: 700;
  box-shadow: 0 8px 20px rgba(10, 132, 255, 0.35);
}}
.dropzone strong {{
  font-size: 17px;
  letter-spacing: -0.01em;
}}
.dropzone span {{
  font-size: 13px;
  color: var(--muted);
}}
.progress-wrap {{
  display: none;
  margin-top: 12px;
}}
.progress-wrap.show {{ display: block; }}
.progress-bar {{
  height: 8px;
  border-radius: 999px;
  background: var(--card-2);
  overflow: hidden;
}}
.progress-fill {{
  height: 100%;
  width: 0%;
  background: var(--accent);
  border-radius: 999px;
  transition: width 0.1s linear;
}}
.status-line {{
  margin-top: 8px;
  font-size: 13px;
  color: var(--muted);
  display: flex;
  justify-content: space-between;
  gap: 8px;
}}
.status-line.ok {{ color: var(--ok); font-weight: 600; }}
.status-line.err {{ color: var(--err); font-weight: 600; }}
.section-title {{
  font-size: 13px;
  font-weight: 700;
  text-transform: uppercase;
  letter-spacing: 0.04em;
  color: var(--muted);
  margin: 0 0 10px;
  display: flex;
  align-items: center;
  justify-content: space-between;
}}
.row {{
  display: flex;
  gap: 8px;
}}
textarea {{
  width: 100%;
  min-height: 62px;
  resize: vertical;
  border-radius: 13px;
  border: 1px solid var(--border);
  background: var(--card-2);
  color: var(--text);
  font: inherit;
  font-size: 15px;
  padding: 10px 12px;
  outline: none;
}}
textarea:focus {{ border-color: var(--accent); }}
button {{
  border: 0;
  border-radius: 12px;
  background: var(--accent);
  color: #fff;
  font: inherit;
  font-size: 14px;
  font-weight: 600;
  padding: 10px 14px;
  cursor: pointer;
  white-space: nowrap;
}}
button:active {{ transform: scale(0.98); background: var(--accent-2); }}
button.secondary {{
  background: var(--card-2);
  color: var(--text);
  border: 1px solid var(--border);
}}
.list {{
  display: flex;
  flex-direction: column;
  gap: 8px;
}}
.item {{
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 10px;
  padding: 10px 12px;
  border-radius: 13px;
  background: var(--card-2);
}}
.item-meta {{
  min-width: 0;
  flex: 1;
}}
.item-name {{
  font-size: 14px;
  font-weight: 600;
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}}
.item-sub {{
  font-size: 12px;
  color: var(--muted);
  margin-top: 2px;
}}
.item a.dl {{
  text-decoration: none;
  background: var(--accent);
  color: #fff;
  font-size: 13px;
  font-weight: 600;
  padding: 7px 12px;
  border-radius: 10px;
  flex-shrink: 0;
}}
.empty {{
  font-size: 13px;
  color: var(--muted);
  padding: 4px 0;
}}
details summary {{
  list-style: none;
  cursor: pointer;
  font-size: 14px;
  font-weight: 700;
  display: flex;
  align-items: center;
  justify-content: space-between;
}}
details summary::-webkit-details-marker {{ display: none; }}
details[open] .toggle-closed {{ display: none; }}
details:not([open]) .toggle-open {{ display: none; }}
.steps {{
  margin: 12px 0 0;
  padding-left: 18px;
  font-size: 13px;
  line-height: 1.55;
  color: var(--muted);
}}
.steps li {{ margin-bottom: 6px; }}
.steps strong {{ color: var(--text); }}
.code-box {{
  margin-top: 10px;
  display: flex;
  align-items: center;
  gap: 8px;
  background: var(--card-2);
  border: 1px solid var(--border);
  border-radius: 12px;
  padding: 8px 10px;
}}
.code-box code {{
  flex: 1;
  min-width: 0;
  font-family: ui-monospace, SFMono-Regular, Menlo, monospace;
  font-size: 11.5px;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  color: var(--text);
}}
</style>
</head>
<body>
<div class="wrap">
  <header>
    <div class="brand">
      <img src="/icon.svg" alt="Beam">
      <div>
        <h1>Beam</h1>
        <p>Sending to {host_esc} ({save_dir_esc})</p>
      </div>
    </div>
    <span class="pill"><span class="dot"></span>Tailnet</span>
  </header>

  <section class="card">
    <label class="dropzone" id="dropzone">
      <input type="file" id="fileInput" multiple>
      <div class="drop-icon">+</div>
      <strong>Send Photos, Videos &amp; Files</strong>
      <span>Tap to pick from iPhone Photos or Files (HEIC auto-converts to JPG)</span>
    </label>
    <div class="progress-wrap" id="progressWrap">
      <div class="progress-bar"><div class="progress-fill" id="progressFill"></div></div>
      <div class="status-line" id="statusLine"><span id="statusText"></span><span id="statusSpeed"></span></div>
    </div>
  </section>

  <section class="card">
    <div class="section-title"><span>Send Link or Text to Clipboard</span></div>
    <div class="row" style="flex-direction:column;">
      <textarea id="textInput" placeholder="Paste a link or snippet to copy directly to {host_esc} clipboard..."></textarea>
      <div class="row" style="justify-content:flex-end;">
        <button id="sendTextBtn" type="button">Send to Clipboard</button>
      </div>
    </div>
    <div class="status-line" id="textStatus" style="display:none;"></div>
  </section>

  <section class="card" id="outboxCard" style="display:none;">
    <div class="section-title">
      <span>From {host_esc}</span>
      <button class="secondary" type="button" id="refreshOutboxBtn" style="padding:4px 10px;font-size:12px;">Refresh</button>
    </div>
    <div class="list" id="outboxList"></div>
  </section>

  <section class="card">
    <div class="section-title"><span>Recent Drops on {host_esc}</span></div>
    <div class="list" id="recentList"><div class="empty">No drops yet in this session.</div></div>
  </section>

  <section class="card">
    <details>
      <summary>
        <span>iOS Share Sheet Setup (1-tap AirDrop flow)</span>
        <span class="toggle-closed" style="color:var(--accent);font-size:12px;">Show steps</span>
        <span class="toggle-open" style="color:var(--accent);font-size:12px;">Hide steps</span>
      </summary>
      <div class="code-box">
        <code id="shortcutUrlCode">{url_esc}</code>
        <button class="secondary" type="button" id="copyUrlBtn" style="padding:6px 10px;font-size:12px;">Copy URL</button>
      </div>
      <ol class="steps">
        <li>Open Apple <strong>Shortcuts</strong> and tap <strong>+</strong> to create a new shortcut named <strong>Beam</strong>.</li>
        <li>Tap the <strong>(i)</strong> button at the bottom and turn on <strong>Show in Share Sheet</strong> (Images, Media, Files, URLs, Text).</li>
        <li>Add action <strong>Repeat with Each</strong> (input: <strong>Shortcut Input</strong>).</li>
        <li>Inside the loop, add <strong>Get Contents of URL</strong>, paste the URL above, set Method to <strong>POST</strong>, and set Request Body to <strong>File</strong> -> <strong>Repeat Item</strong> (or <strong>Form</strong> with key <code>file</code> = <strong>Repeat Item</strong> to preserve original filenames).</li>
      </ol>
    </details>
  </section>
</div>

<script>
const TOKEN = {token_js};
const SHORTCUT_URL = {shortcut_url_js};
const dropzone = document.getElementById('dropzone');
const fileInput = document.getElementById('fileInput');
const progressWrap = document.getElementById('progressWrap');
const progressFill = document.getElementById('progressFill');
const statusLine = document.getElementById('statusLine');
const statusText = document.getElementById('statusText');
const statusSpeed = document.getElementById('statusSpeed');
const textInput = document.getElementById('textInput');
const sendTextBtn = document.getElementById('sendTextBtn');
const textStatus = document.getElementById('textStatus');
const outboxCard = document.getElementById('outboxCard');
const outboxList = document.getElementById('outboxList');
const recentList = document.getElementById('recentList');
const copyUrlBtn = document.getElementById('copyUrlBtn');
const refreshOutboxBtn = document.getElementById('refreshOutboxBtn');

function fmtSize(n) {{
  if (n >= 1073741824) return (n / 1073741824).toFixed(2) + ' GB';
  if (n >= 1048576) return (n / 1048576).toFixed(1) + ' MB';
  if (n >= 1024) return (n / 1024).toFixed(1) + ' KB';
  return n + ' B';
}}

function uploadFiles(files) {{
  if (!files || !files.length) return;
  const form = new FormData();
  let totalBytes = 0;
  for (const f of files) {{
    form.append('file', f, f.name);
    totalBytes += f.size;
  }}

  progressWrap.classList.add('show');
  statusLine.className = 'status-line';
  progressFill.style.width = '2%';
  statusText.textContent = files.length === 1
    ? 'Sending ' + files[0].name + '...'
    : 'Sending ' + files.length + ' files (' + fmtSize(totalBytes) + ')...';
  statusSpeed.textContent = '';

  const started = performance.now();
  const xhr = new XMLHttpRequest();
  xhr.open('POST', '/beam');
  xhr.setRequestHeader('X-Beam-Token', TOKEN);

  xhr.upload.onprogress = (ev) => {{
    if (!ev.lengthComputable) return;
    const pct = Math.min(100, Math.round((ev.loaded / ev.total) * 100));
    progressFill.style.width = pct + '%';
    const secs = Math.max(0.05, (performance.now() - started) / 1000);
    statusSpeed.textContent = pct + '% - ' + fmtSize(ev.loaded / secs) + '/s';
  }};

  xhr.onload = () => {{
    if (xhr.status >= 200 && xhr.status < 300) {{
      progressFill.style.width = '100%';
      statusLine.className = 'status-line ok';
      const elapsed = ((performance.now() - started) / 1000).toFixed(1);
      statusText.textContent = files.length === 1
        ? 'Sent ' + files[0].name
        : 'Sent ' + files.length + ' files';
      statusSpeed.textContent = elapsed + 's';
      fileInput.value = '';
      refreshLists();
    }} else {{
      statusLine.className = 'status-line err';
      statusText.textContent = 'Upload failed (' + xhr.status + ')';
      statusSpeed.textContent = '';
    }}
  }};

  xhr.onerror = () => {{
    statusLine.className = 'status-line err';
    statusText.textContent = 'Network error during upload';
    statusSpeed.textContent = '';
  }};

  xhr.send(form);
}}

fileInput.addEventListener('change', () => uploadFiles(fileInput.files));
dropzone.addEventListener('dragover', (e) => {{ e.preventDefault(); dropzone.classList.add('active'); }});
dropzone.addEventListener('dragleave', () => dropzone.classList.remove('active'));
dropzone.addEventListener('drop', (e) => {{
  e.preventDefault();
  dropzone.classList.remove('active');
  uploadFiles(e.dataTransfer.files);
}});

sendTextBtn.addEventListener('click', async () => {{
  const val = textInput.value.trim();
  if (!val) return;
  textStatus.style.display = 'flex';
  textStatus.className = 'status-line';
  textStatus.textContent = 'Sending...';
  try {{
    const res = await fetch('/api/text', {{
      method: 'POST',
      headers: {{ 'Content-Type': 'text/plain; charset=utf-8', 'X-Beam-Token': TOKEN }},
      body: val
    }});
    if (res.ok) {{
      textStatus.className = 'status-line ok';
      textStatus.textContent = 'Copied to clipboard!';
      textInput.value = '';
      refreshLists();
    }} else {{
      textStatus.className = 'status-line err';
      textStatus.textContent = 'Failed (' + res.status + ')';
    }}
  }} catch (_) {{
    textStatus.className = 'status-line err';
    textStatus.textContent = 'Network error';
  }}
}});

copyUrlBtn.addEventListener('click', async () => {{
  try {{
    await navigator.clipboard.writeText(SHORTCUT_URL);
    copyUrlBtn.textContent = 'Copied!';
    setTimeout(() => copyUrlBtn.textContent = 'Copy URL', 1800);
  }} catch (_) {{
    prompt('Copy Shortcut URL:', SHORTCUT_URL);
  }}
}});

refreshOutboxBtn.addEventListener('click', refreshLists);

function makeItem(name, sub, downloadHref) {{
  const div = document.createElement('div');
  div.className = 'item';
  const meta = document.createElement('div');
  meta.className = 'item-meta';
  const n = document.createElement('div');
  n.className = 'item-name';
  n.textContent = name;
  const s = document.createElement('div');
  s.className = 'item-sub';
  s.textContent = sub;
  meta.appendChild(n);
  meta.appendChild(s);
  div.appendChild(meta);
  if (downloadHref) {{
    const a = document.createElement('a');
    a.className = 'dl';
    a.href = downloadHref;
    a.setAttribute('download', name);
    a.textContent = 'Save';
    div.appendChild(a);
  }}
  return div;
}}

async function refreshLists() {{
  try {{
    const [recentRes, outboxRes] = await Promise.all([
      fetch('/api/recent', {{ headers: {{ 'X-Beam-Token': TOKEN }} }}),
      fetch('/api/outbox', {{ headers: {{ 'X-Beam-Token': TOKEN }} }})
    ]);
    if (recentRes.ok) {{
      const items = await recentRes.json();
      recentList.innerHTML = '';
      if (!items.length) {{
        const e = document.createElement('div');
        e.className = 'empty';
        e.textContent = 'No drops yet in this session.';
        recentList.appendChild(e);
      }} else {{
        for (const it of items.slice(0, 12)) {{
          recentList.appendChild(makeItem(it.title, it.kind + ' - ' + fmtSize(it.size), null));
        }}
      }}
    }}
    if (outboxRes.ok) {{
      const items = await outboxRes.json();
      outboxList.innerHTML = '';
      if (items.length) {{
        outboxCard.style.display = 'block';
        const tokSuffix = window.location.search.includes('token=')
          ? '?token=' + encodeURIComponent(TOKEN)
          : '';
        for (const it of items) {{
          outboxList.appendChild(makeItem(it.filename, fmtSize(it.size), '/outbox/' + encodeURIComponent(it.id) + tokSuffix));
        }}
      }} else {{
        outboxCard.style.display = 'none';
      }}
    }}
  }} catch (_) {{}}
}}

refreshLists();
</script>
</body>
</html>
"##
    )
}

pub fn render_guest_html(
    host_label: &str,
    token: &str,
    remaining_secs: u64,
    remaining_files: usize,
    remaining_bytes: u64,
    base_path: &str,
) -> String {
    let host_esc = html_escape(host_label);
    let base_clean = base_path.trim_end_matches('/');
    let icon_url = format!("{base_clean}/{token}/icon.svg");
    let upload_url_js = escape_json_str(&format!("{base_clean}/{token}/upload"));
    let text_url_js = escape_json_str(&format!("{base_clean}/{token}/text"));
    let rem_mb = remaining_bytes / (1024 * 1024);

    format!(
        r##"<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1, viewport-fit=cover">
<meta name="robots" content="noindex, nofollow">
<link rel="icon" type="image/svg+xml" href="{icon_url}">
<title>Beam to {host_esc}</title>
<style>
:root {{
  color-scheme: light dark;
  --bg: #f3f5f8;
  --card: #ffffff;
  --card-2: #edf1f7;
  --text: #111827;
  --muted: #667085;
  --accent: #0a84ff;
  --accent-2: #0066d6;
  --ok: #16a34a;
  --err: #dc2626;
  --border: rgba(15, 23, 42, 0.09);
  --shadow: 0 8px 28px rgba(15, 23, 42, 0.07);
}}
@media (prefers-color-scheme: dark) {{
  :root {{
    --bg: #0c0e14;
    --card: #161a24;
    --card-2: #1f2533;
    --text: #f3f6fb;
    --muted: #98a2b3;
    --accent: #3b9eff;
    --accent-2: #1b82f2;
    --ok: #22c55e;
    --err: #f87171;
    --border: rgba(255, 255, 255, 0.08);
    --shadow: 0 12px 32px rgba(0, 0, 0, 0.42);
  }}
}}
* {{ box-sizing: border-box; -webkit-tap-highlight-color: transparent; }}
body {{
  margin: 0;
  font-family: -apple-system, BlinkMacSystemFont, "SF Pro Display", "Segoe UI", system-ui, sans-serif;
  background: var(--bg);
  color: var(--text);
  padding: max(18px, env(safe-area-inset-top)) 16px max(28px, env(safe-area-inset-bottom));
}}
.wrap {{
  max-width: 520px;
  margin: 0 auto;
  display: flex;
  flex-direction: column;
  gap: 14px;
}}
header {{
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 10px;
  padding: 2px 4px;
}}
.brand {{
  display: flex;
  align-items: center;
  gap: 12px;
}}
.brand img {{
  width: 40px;
  height: 40px;
  border-radius: 11px;
  box-shadow: 0 4px 12px rgba(10, 132, 255, 0.32);
}}
.brand h1 {{
  font-size: 20px;
  font-weight: 700;
  margin: 0;
  letter-spacing: -0.02em;
}}
.brand p {{
  margin: 2px 0 0;
  font-size: 13px;
  color: var(--muted);
}}
.pill {{
  display: inline-flex;
  align-items: center;
  gap: 6px;
  padding: 5px 10px;
  border-radius: 999px;
  font-size: 12px;
  font-weight: 600;
  background: var(--card);
  border: 1px solid var(--border);
  color: var(--muted);
  white-space: nowrap;
}}
.card {{
  background: var(--card);
  border: 1px solid var(--border);
  border-radius: 20px;
  padding: 16px;
  box-shadow: var(--shadow);
}}
.dropzone {{
  position: relative;
  display: flex;
  flex-direction: column;
  align-items: center;
  justify-content: center;
  text-align: center;
  gap: 10px;
  padding: 36px 18px;
  border-radius: 16px;
  border: 2px dashed rgba(10, 132, 255, 0.42);
  background: linear-gradient(180deg, rgba(10, 132, 255, 0.08), rgba(10, 132, 255, 0.02));
  cursor: pointer;
}}
.dropzone.active {{
  transform: scale(0.99);
  border-color: var(--accent);
  background: rgba(10, 132, 255, 0.14);
}}
.dropzone input[type="file"] {{
  position: absolute;
  inset: 0;
  opacity: 0;
  cursor: pointer;
  width: 100%;
  height: 100%;
}}
.drop-icon {{
  width: 52px;
  height: 52px;
  border-radius: 16px;
  background: var(--accent);
  color: #fff;
  display: grid;
  place-items: center;
  font-size: 26px;
  font-weight: 700;
  box-shadow: 0 8px 20px rgba(10, 132, 255, 0.35);
}}
.dropzone strong {{ font-size: 17px; }}
.dropzone span {{ font-size: 13px; color: var(--muted); }}
.progress-wrap {{ display: none; margin-top: 12px; }}
.progress-wrap.show {{ display: block; }}
.progress-bar {{
  height: 8px;
  border-radius: 999px;
  background: var(--card-2);
  overflow: hidden;
}}
.progress-fill {{
  height: 100%;
  width: 0%;
  background: var(--accent);
  border-radius: 999px;
  transition: width 0.1s linear;
}}
.status-line {{
  margin-top: 8px;
  font-size: 13px;
  color: var(--muted);
  display: flex;
  justify-content: space-between;
  gap: 8px;
}}
.status-line.ok {{ color: var(--ok); font-weight: 600; }}
.status-line.err {{ color: var(--err); font-weight: 600; }}
.section-title {{
  font-size: 13px;
  font-weight: 700;
  text-transform: uppercase;
  letter-spacing: 0.04em;
  color: var(--muted);
  margin: 0 0 10px;
}}
textarea {{
  width: 100%;
  min-height: 62px;
  resize: vertical;
  border-radius: 13px;
  border: 1px solid var(--border);
  background: var(--card-2);
  color: var(--text);
  font: inherit;
  font-size: 15px;
  padding: 10px 12px;
  outline: none;
}}
textarea:focus {{ border-color: var(--accent); }}
button {{
  border: 0;
  border-radius: 12px;
  background: var(--accent);
  color: #fff;
  font: inherit;
  font-size: 14px;
  font-weight: 600;
  padding: 10px 16px;
  cursor: pointer;
}}
button:active {{ transform: scale(0.98); background: var(--accent-2); }}
button:disabled {{ opacity: 0.5; cursor: not-allowed; }}
.meta-row {{
  display: flex;
  justify-content: space-between;
  font-size: 12px;
  color: var(--muted);
  padding: 0 4px;
}}
</style>
</head>
<body>
<div class="wrap">
  <header>
    <div class="brand">
      <img src="{icon_url}" alt="Beam">
      <div>
        <h1>Beam to {host_esc}</h1>
        <p>One-time drop link (no app needed)</p>
      </div>
    </div>
    <span class="pill" id="timerPill">--:--</span>
  </header>

  <section class="card">
    <label class="dropzone" id="dropzone">
      <input type="file" id="fileInput" multiple>
      <div class="drop-icon">+</div>
      <strong>Send Photos, Videos &amp; Files</strong>
      <span>Tap to select from your device</span>
    </label>
    <div class="progress-wrap" id="progressWrap">
      <div class="progress-bar"><div class="progress-fill" id="progressFill"></div></div>
      <div class="status-line" id="statusLine"><span id="statusText"></span><span id="statusSpeed"></span></div>
    </div>
  </section>

  <div class="meta-row">
    <span id="quotaFiles">{remaining_files} file(s) remaining</span>
    <span id="quotaBytes">{rem_mb} MB remaining</span>
  </div>

  <section class="card">
    <div class="section-title">Send a Link or Note</div>
    <div style="display:flex;flex-direction:column;gap:8px;">
      <textarea id="textInput" placeholder="Paste a link or short note..."></textarea>
      <div style="display:flex;justify-content:flex-end;">
        <button id="sendTextBtn" type="button">Send Note</button>
      </div>
    </div>
    <div class="status-line" id="textStatus" style="display:none;"></div>
  </section>
</div>

<script>
const UPLOAD_URL = {upload_url_js};
const TEXT_URL = {text_url_js};
let remainingSecs = {remaining_secs};
let remainingFiles = {remaining_files};
let remainingBytes = {remaining_bytes};

const timerPill = document.getElementById('timerPill');
const quotaFiles = document.getElementById('quotaFiles');
const quotaBytes = document.getElementById('quotaBytes');
const dropzone = document.getElementById('dropzone');
const fileInput = document.getElementById('fileInput');
const progressWrap = document.getElementById('progressWrap');
const progressFill = document.getElementById('progressFill');
const statusLine = document.getElementById('statusLine');
const statusText = document.getElementById('statusText');
const statusSpeed = document.getElementById('statusSpeed');
const textInput = document.getElementById('textInput');
const sendTextBtn = document.getElementById('sendTextBtn');
const textStatus = document.getElementById('textStatus');

function fmtSize(n) {{
  if (n >= 1073741824) return (n / 1073741824).toFixed(2) + ' GB';
  if (n >= 1048576) return (n / 1048576).toFixed(1) + ' MB';
  if (n >= 1024) return (n / 1024).toFixed(1) + ' KB';
  return n + ' B';
}}

function renderTimer() {{
  if (remainingSecs <= 0) {{
    timerPill.textContent = 'Expired';
    fileInput.disabled = true;
    sendTextBtn.disabled = true;
    return;
  }}
  const m = Math.floor(remainingSecs / 60);
  const s = remainingSecs % 60;
  timerPill.textContent = m + ':' + String(s).padStart(2, '0');
}}

function renderQuota() {{
  quotaFiles.textContent = remainingFiles + ' file(s) remaining';
  quotaBytes.textContent = fmtSize(Math.max(0, remainingBytes)) + ' remaining';
  if (remainingFiles <= 0 || remainingBytes <= 0) {{
    fileInput.disabled = true;
    sendTextBtn.disabled = true;
  }}
}}

renderTimer();
renderQuota();
setInterval(() => {{
  if (remainingSecs > 0) {{
    remainingSecs -= 1;
    renderTimer();
  }}
}}, 1000);

function uploadFiles(files) {{
  if (!files || !files.length) return;
  const form = new FormData();
  let totalBytes = 0;
  for (const f of files) {{
    form.append('file', f, f.name);
    totalBytes += f.size;
  }}
  progressWrap.classList.add('show');
  statusLine.className = 'status-line';
  progressFill.style.width = '2%';
  statusText.textContent = files.length === 1
    ? 'Sending ' + files[0].name + '...'
    : 'Sending ' + files.length + ' files (' + fmtSize(totalBytes) + ')...';
  statusSpeed.textContent = '';

  const started = performance.now();
  const xhr = new XMLHttpRequest();
  xhr.open('POST', UPLOAD_URL);
  xhr.upload.onprogress = (ev) => {{
    if (!ev.lengthComputable) return;
    const pct = Math.min(100, Math.round((ev.loaded / ev.total) * 100));
    progressFill.style.width = pct + '%';
    const secs = Math.max(0.05, (performance.now() - started) / 1000);
    statusSpeed.textContent = pct + '% - ' + fmtSize(ev.loaded / secs) + '/s';
  }};
  xhr.onload = () => {{
    if (xhr.status >= 200 && xhr.status < 300) {{
      progressFill.style.width = '100%';
      statusLine.className = 'status-line ok';
      const elapsed = ((performance.now() - started) / 1000).toFixed(1);
      statusText.textContent = files.length === 1 ? 'Sent ' + files[0].name : 'Sent ' + files.length + ' files';
      statusSpeed.textContent = elapsed + 's';
      fileInput.value = '';
      try {{
        const data = JSON.parse(xhr.responseText);
        if (typeof data.remaining_files === 'number') remainingFiles = data.remaining_files;
        if (typeof data.remaining_bytes === 'number') remainingBytes = data.remaining_bytes;
        renderQuota();
      }} catch (_) {{}}
    }} else {{
      statusLine.className = 'status-line err';
      try {{
        const data = JSON.parse(xhr.responseText);
        statusText.textContent = data.error || ('Upload failed (' + xhr.status + ')');
      }} catch (_) {{
        statusText.textContent = 'Upload failed (' + xhr.status + ')';
      }}
      statusSpeed.textContent = '';
    }}
  }};
  xhr.onerror = () => {{
    statusLine.className = 'status-line err';
    statusText.textContent = 'Network error during upload';
    statusSpeed.textContent = '';
  }};
  xhr.send(form);
}}

fileInput.addEventListener('change', () => uploadFiles(fileInput.files));
dropzone.addEventListener('dragover', (e) => {{ e.preventDefault(); dropzone.classList.add('active'); }});
dropzone.addEventListener('dragleave', () => dropzone.classList.remove('active'));
dropzone.addEventListener('drop', (e) => {{
  e.preventDefault();
  dropzone.classList.remove('active');
  uploadFiles(e.dataTransfer.files);
}});

sendTextBtn.addEventListener('click', async () => {{
  const val = textInput.value.trim();
  if (!val) return;
  textStatus.style.display = 'flex';
  textStatus.className = 'status-line';
  textStatus.textContent = 'Sending...';
  try {{
    const res = await fetch(TEXT_URL, {{
      method: 'POST',
      headers: {{ 'Content-Type': 'text/plain; charset=utf-8' }},
      body: val
    }});
    if (res.ok) {{
      textStatus.className = 'status-line ok';
      textStatus.textContent = 'Sent!';
      textInput.value = '';
    }} else {{
      textStatus.className = 'status-line err';
      textStatus.textContent = 'Failed (' + res.status + ')';
    }}
  }} catch (_) {{
    textStatus.className = 'status-line err';
    textStatus.textContent = 'Network error';
  }}
}});
</script>
</body>
</html>
"##
    )
}

fn html_escape(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            c => out.push(c),
        }
    }
    out
}
