const I18N = {
  zh: {
    subtitle: '纯本地 WebAssembly 图像压缩、智能裁切与画质评估实验室',
    privacy: '100% 本地 WASM · 零上传',
    releases: '下载 Releases',
    sourceLabel: '输入图片',
    dropHint: '拖拽或点击选择 PNG / JPEG / WebP / BMP / TIFF',
    sampleGradient: '渐变透明卡片',
    samplePortrait: '暖色人像构图',
    sampleLandscape: '高细节风景',
    modeCompress: '压缩转码',
    modeCrop: '智能裁切',
    modeBlur: '隐私打码',
    formatLabel: '输出格式',
    budgetLabel: '压缩策略',
    budgetQuality: '固定画质 (Quality)',
    budgetTargetKb: '目标体积 (Target KB)',
    budgetMinSsim: '感知画质 (Min SSIMULACRA2)',
    qualityLabel: '画质',
    targetKbLabel: '目标上限 (KiB)',
    maxSideLabel: '最长边上限 (0 = 原图)',
    pngColorsLabel: '调色板色数',
    pngDitherLabel: 'Floyd-Steinberg 抖动',
    avifSpeedLabel: 'AVIF 编码速度 (1=最小, 10=最快)',
    autoOrient: 'EXIF 自动扶正',
    iccSrgb: 'ICC 转 sRGB (防 P3 发灰)',
    aspectLabel: '裁切比例',
    showOverlay: '在对比图显示焦点与裁切框',
    blurModeLabel: '打码模式',
    blurGaussian: '高斯模糊 (Gaussian)',
    blurPixelate: '像素化马赛克 (Pixelate)',
    blurBoth: '马赛克 + 高斯 (Strong)',
    blurIntensityLabel: '强度系数 (div)',
    runBtn: '执行处理',
    downloadBtn: '下载',
    sliderHint: '拖动中间滑块对比原图（左）与输出（右）',
    metricBefore: '原始体积',
    metricAfter: '输出体积',
    metricSaved: '节省比例',
    metricTime: '耗时',
    paletteTitle: '主色调 & 渐变洗染 (点击色块复制)',
    thumbhashTitle: 'ThumbHash 紧凑占位符',
  },
  en: {
    subtitle: 'Local-only WebAssembly image compression, smart crop & perceptual quality lab',
    privacy: '100% Local WASM · Zero Upload',
    releases: 'Releases',
    sourceLabel: 'Source Image',
    dropHint: 'Drop or click to pick PNG / JPEG / WebP / BMP / TIFF',
    sampleGradient: 'Alpha Gradient Card',
    samplePortrait: 'Warm Portrait',
    sampleLandscape: 'Detailed Landscape',
    modeCompress: 'Compress',
    modeCrop: 'Smart Crop',
    modeBlur: 'Blur',
    formatLabel: 'Output Format',
    budgetLabel: 'Budget Mode',
    budgetQuality: 'Quality',
    budgetTargetKb: 'Target Size (KiB)',
    budgetMinSsim: 'Min SSIMULACRA2',
    qualityLabel: 'Quality',
    targetKbLabel: 'Target Ceiling (KiB)',
    maxSideLabel: 'Max Longest Side (0 = keep)',
    pngColorsLabel: 'Palette Colors',
    pngDitherLabel: 'Floyd-Steinberg Dither',
    avifSpeedLabel: 'AVIF Speed (1=smallest, 10=fastest)',
    autoOrient: 'EXIF Auto-Orient',
    iccSrgb: 'ICC → sRGB (Wide Gamut Fix)',
    aspectLabel: 'Aspect Ratio',
    showOverlay: 'Show focal point & crop box',
    blurModeLabel: 'Blur Mode',
    blurGaussian: 'Gaussian Blur',
    blurPixelate: 'Pixelate Mosaic',
    blurBoth: 'Pixelate + Gaussian',
    blurIntensityLabel: 'Intensity (div)',
    runBtn: 'Process',
    downloadBtn: 'Download',
    sliderHint: 'Drag divider to compare original (left) vs output (right)',
    metricBefore: 'Original Size',
    metricAfter: 'Output Size',
    metricSaved: 'Saved',
    metricTime: 'Time',
    paletteTitle: 'Dominant Palette & Wash (click to copy)',
    thumbhashTitle: 'ThumbHash Placeholder',
  },
};

const state = {
  lang: 'zh',
  mode: 'compress',
  sourceBytes: null,
  sourceName: 'sample.png',
  sourceUrl: null,
  outputUrl: null,
  outputBlob: null,
  outputName: 'output.jpg',
  inspectInfo: null,
  wasmVersion: null,
  reqId: 0,
  pending: new Map(),
};

const worker = new Worker('./worker.js', { type: 'module' });
worker.onmessage = (ev) => {
  const { id, ok, result, error } = ev.data;
  const entry = state.pending.get(id);
  if (!entry) return;
  state.pending.delete(id);
  if (ok) entry.resolve(result);
  else entry.reject(new Error(error));
};

function callWorker(type, payload) {
  return new Promise((resolve, reject) => {
    const id = ++state.reqId;
    state.pending.set(id, { resolve, reject });
    worker.postMessage({ id, type, payload });
  });
}

const el = (id) => document.getElementById(id);

function setStatus(msg, isError = false) {
  const s = el('statusText');
  s.textContent = msg;
  s.classList.toggle('error', isError);
}

function fmtBytes(n) {
  if (n < 1024) return `${n} B`;
  if (n < 1024 * 1024) return `${(n / 1024).toFixed(1)} KiB`;
  return `${(n / (1024 * 1024)).toFixed(2)} MiB`;
}

function applyLang() {
  const dict = I18N[state.lang];
  document.documentElement.lang = state.lang === 'zh' ? 'zh-CN' : 'en';
  el('langToggle').textContent = state.lang === 'zh' ? 'EN' : '中文';
  document.querySelectorAll('[data-i18n]').forEach((node) => {
    const key = node.dataset.i18n;
    if (dict[key]) node.textContent = dict[key];
  });
}

function syncControlVisibility() {
  const fmtVal = el('formatSelect').value;
  const budget = el('budgetMode').value;
  const isLossless = fmtVal === 'png-lossless' || fmtVal === 'webp-lossless';
  const isPngQuant = fmtVal === 'png-quant';
  const isAvif = fmtVal === 'avif';

  el('encodeControls').classList.toggle('hidden', state.mode === 'blur');
  el('cropControls').classList.toggle('hidden', state.mode !== 'crop');
  el('blurControls').classList.toggle('hidden', state.mode !== 'blur');

  el('budgetRow').classList.toggle('hidden', isLossless);
  el('qualityRow').classList.toggle('hidden', isLossless || budget !== 'quality');
  el('targetKbRow').classList.toggle('hidden', isLossless || budget !== 'target_kb');
  el('minSsimRow').classList.toggle('hidden', isLossless || budget !== 'min_ssim' || isAvif);
  el('pngExtras').classList.toggle('hidden', !isPngQuant);
  el('avifExtras').classList.toggle('hidden', !isAvif);

  if (isAvif && budget === 'min_ssim') {
    el('budgetMode').value = 'quality';
    el('qualityRow').classList.remove('hidden');
    el('minSsimRow').classList.add('hidden');
  }
  renderOverlay();
}

function parseFormatSelection() {
  const val = el('formatSelect').value;
  if (val === 'avif') return { format: 'avif', lossless: false };
  if (val === 'jpeg') return { format: 'jpeg', lossless: false };
  if (val === 'png-quant') return { format: 'png', lossless: false };
  if (val === 'png-lossless') return { format: 'png', lossless: true };
  return { format: 'webp', lossless: true };
}

function setSplit(pct) {
  const clamped = Math.max(2, Math.min(98, pct));
  el('splitHandle').style.left = `${clamped}%`;
  el('afterClip').style.clipPath = `inset(0 0 0 ${clamped}%)`;
}

function setupSlider() {
  const stage = el('compareStage');
  let dragging = false;
  const move = (clientX) => {
    const rect = stage.getBoundingClientRect();
    setSplit(((clientX - rect.left) / rect.width) * 100);
  };
  stage.addEventListener('pointerdown', (e) => {
    dragging = true;
    stage.setPointerCapture(e.pointerId);
    move(e.clientX);
  });
  stage.addEventListener('pointermove', (e) => {
    if (dragging) move(e.clientX);
  });
  stage.addEventListener('pointerup', () => { dragging = false; });
}

function renderOverlay() {
  const svg = el('cropOverlay');
  const show = state.mode === 'crop' && el('showOverlayCheck').checked && state.inspectInfo;
  svg.classList.toggle('hidden', !show);
  if (!show) return;

  const { width, height, focal, crop_rect } = state.inspectInfo;
  svg.setAttribute('viewBox', `0 0 ${width} ${height}`);
  const fx = focal.focus_x * width;
  const fy = focal.focus_y * height;
  const strokeW = Math.max(2, Math.min(width, height) * 0.006);
  svg.innerHTML = `
    <rect x="${crop_rect.x}" y="${crop_rect.y}" width="${crop_rect.width}" height="${crop_rect.height}"
      fill="none" stroke="#38bdf8" stroke-width="${strokeW}" stroke-dasharray="${strokeW * 3} ${strokeW * 2}" />
    <circle cx="${fx}" cy="${fy}" r="${strokeW * 3.2}" fill="rgba(34,197,94,0.3)" stroke="#22c55e" stroke-width="${strokeW}" />
    <circle cx="${fx}" cy="${fy}" r="${strokeW * 1.1}" fill="#22c55e" />
  `;
}

function renderSwatches(palette) {
  const container = el('swatches');
  container.innerHTML = '';
  const items = [
    ['Dominant', palette.dominant],
    ['Wash Top', palette.wash_top],
    ['Wash Mid', palette.wash_mid],
    ['Contrast', palette.contrast],
    ['Text', palette.content_text],
  ];
  for (const [label, hex] of items) {
    const btn = document.createElement('button');
    btn.type = 'button';
    btn.className = 'swatch';
    btn.innerHTML = `<span class="swatch-color" style="background:${hex}"></span><span class="swatch-label">${label}<br>${hex}</span>`;
    btn.addEventListener('click', () => {
      navigator.clipboard?.writeText(hex).catch(() => {});
      setStatus(`Copied ${hex}`);
    });
    container.appendChild(btn);
  }
}

async function generateSamplePng(kind) {
  const canvas = document.createElement('canvas');
  canvas.width = 720;
  canvas.height = 480;
  const ctx = canvas.getContext('2d');

  if (kind === 'gradient') {
    ctx.clearRect(0, 0, 720, 480);
    const bg = ctx.createLinearGradient(40, 40, 680, 440);
    bg.addColorStop(0, '#0ea5e9');
    bg.addColorStop(0.5, '#6366f1');
    bg.addColorStop(1, '#ec4899');
    ctx.fillStyle = bg;
    ctx.beginPath();
    ctx.roundRect(48, 48, 624, 384, 36);
    ctx.fill();
    ctx.fillStyle = 'rgba(255,255,255,0.22)';
    ctx.beginPath();
    ctx.arc(520, 170, 96, 0, Math.PI * 2);
    ctx.fill();
    ctx.fillStyle = '#ffffff';
    ctx.font = 'bold 54px system-ui, sans-serif';
    ctx.fillText('media-codec-rs', 96, 220);
    ctx.font = '24px system-ui, sans-serif';
    ctx.fillStyle = 'rgba(255,255,255,0.88)';
    ctx.fillText('Alpha · NeuQuant · Floyd-Steinberg · AVIF', 96, 272);
  } else if (kind === 'portrait') {
    const sky = ctx.createLinearGradient(0, 0, 0, 480);
    sky.addColorStop(0, '#1e3a5f');
    sky.addColorStop(1, '#3b5978');
    ctx.fillStyle = sky;
    ctx.fillRect(0, 0, 720, 480);
    ctx.fillStyle = '#e5a988';
    ctx.beginPath();
    ctx.arc(460, 180, 72, 0, Math.PI * 2);
    ctx.fill();
    ctx.fillStyle = '#1f2937';
    ctx.beginPath();
    ctx.arc(460, 145, 76, Math.PI, Math.PI * 2);
    ctx.fill();
    ctx.fillStyle = '#d97757';
    ctx.beginPath();
    ctx.ellipse(460, 390, 130, 140, 0, 0, Math.PI * 2);
    ctx.fill();
    ctx.fillStyle = '#f59e0b';
    ctx.globalAlpha = 0.25;
    ctx.beginPath();
    ctx.arc(200, 130, 110, 0, Math.PI * 2);
    ctx.fill();
    ctx.globalAlpha = 1;
  } else {
    const sky = ctx.createLinearGradient(0, 0, 0, 300);
    sky.addColorStop(0, '#0f172a');
    sky.addColorStop(0.6, '#38bdf8');
    sky.addColorStop(1, '#fde68a');
    ctx.fillStyle = sky;
    ctx.fillRect(0, 0, 720, 480);
    ctx.fillStyle = '#f59e0b';
    ctx.beginPath();
    ctx.arc(540, 130, 48, 0, Math.PI * 2);
    ctx.fill();
    const layers = [
      ['#334155', 270, 55, 0.011],
      ['#1e293b', 330, 42, 0.016],
      ['#0f172a', 390, 28, 0.025],
    ];
    for (const [color, base, amp, freq] of layers) {
      ctx.fillStyle = color;
      ctx.beginPath();
      ctx.moveTo(0, 480);
      for (let x = 0; x <= 720; x += 6) {
        ctx.lineTo(x, base - Math.sin(x * freq) * amp - Math.cos(x * freq * 2.3) * (amp * 0.4));
      }
      ctx.lineTo(720, 480);
      ctx.closePath();
      ctx.fill();
    }
    for (let i = 0; i < 650; i++) {
      ctx.fillStyle = i % 2 ? 'rgba(255,255,255,0.12)' : 'rgba(56,189,248,0.15)';
      ctx.fillRect((i * 197) % 720, (i * 89) % 480, 3, 3);
    }
  }

  const blob = await new Promise((res) => canvas.toBlob(res, 'image/png'));
  const bytes = new Uint8Array(await blob.arrayBuffer());
  return { bytes, name: `${kind}.png` };
}

async function loadImageBytes(bytes, name) {
  state.sourceBytes = bytes;
  state.sourceName = name;
  if (state.sourceUrl) URL.revokeObjectURL(state.sourceUrl);
  state.sourceUrl = URL.createObjectURL(new Blob([bytes]));
  el('beforeImg').src = state.sourceUrl;
  el('mBefore').textContent = fmtBytes(bytes.length);

  try {
    setStatus('Inspecting image…');
    const aspectRatio = parseFloat(el('aspectSelect').value) || 1.0;
    const { info, thumbhashPng } = await callWorker('inspect', { bytes, aspectRatio });
    state.inspectInfo = info;
    el('dimBadge').textContent = `${info.width}×${info.height} · ${info.kind}`;
    el('iccNote').textContent = info.has_icc
      ? 'Embedded ICC profile detected (auto-converted to sRGB when checked).'
      : 'No embedded ICC profile (assumed sRGB).';
    renderSwatches(info.palette);
    el('thLen').textContent = `${info.thumbhash_len} B`;
    el('thB64').textContent = info.thumbhash_base64;
    el('thHex').textContent = info.thumbhash_hex;
    el('thumbhashPreview').src = URL.createObjectURL(new Blob([thumbhashPng], { type: 'image/png' }));
    renderOverlay();
  } catch (err) {
    setStatus(`Inspect error: ${err.message}`, true);
  }
  await runProcess();
}

async function runProcess() {
  if (!state.sourceBytes) return;
  const { format, lossless } = parseFormatSelection();
  const budget = el('budgetMode').value;
  const targetKb = !lossless && budget === 'target_kb' ? parseInt(el('targetKbInput').value, 10) || 0 : 0;
  const minSsim = !lossless && budget === 'min_ssim' && format !== 'avif'
    ? parseFloat(el('minSsimInput').value) || 0
    : 0;

  el('runBtn').disabled = true;
  setStatus(state.lang === 'zh' ? 'WASM 计算中…' : 'Encoding in WASM…');
  try {
    const res = await callWorker('process', {
      bytes: state.sourceBytes,
      mode: state.mode,
      format,
      lossless,
      quality: parseFloat(el('qualityInput').value),
      maxSide: parseInt(el('maxSideInput').value, 10) || 0,
      targetKb,
      minSsim,
      pngColors: parseInt(el('pngColorsInput').value, 10) || 128,
      pngDither: parseFloat(el('pngDitherInput').value),
      avifSpeed: parseInt(el('avifSpeedInput').value, 10) || 7,
      autoOrient: el('autoOrientCheck').checked,
      convertIcc: el('iccCheck').checked,
      aspectRatio: parseFloat(el('aspectSelect').value) || 1.0,
      blurMode: parseInt(el('blurModeSelect').value, 10) || 0,
      blurDiv: parseFloat(el('blurDivInput').value) || 16,
    });

    if (state.outputUrl) URL.revokeObjectURL(state.outputUrl);
    state.outputBlob = new Blob([res.buffer], { type: res.mime });
    state.outputUrl = URL.createObjectURL(state.outputBlob);
    const base = state.sourceName.replace(/\.[^.]+$/, '');
    state.outputName = `${base}.${res.ext}`;
    el('afterImg').src = state.outputUrl;
    el('downloadBtn').disabled = false;

    const afterLen = state.outputBlob.size;
    const saved = (1 - afterLen / Math.max(1, state.sourceBytes.length)) * 100;
    el('mAfter').textContent = fmtBytes(afterLen);
    el('mSaved').textContent = `${saved >= 0 ? '-' : '+'}${Math.abs(saved).toFixed(1)}%`;
    el('mTime').textContent = `${res.elapsedMs.toFixed(0)} ms`;
    if (res.ssim != null) {
      el('mSsim').textContent = res.ssim.toFixed(2);
      el('mGrade').textContent = res.grade;
    } else if (format === 'avif') {
      el('mSsim').textContent = 'N/A';
      el('mGrade').textContent = 'AV1 decode unavailable in WASM';
    } else {
      el('mSsim').textContent = '—';
      el('mGrade').textContent = '—';
    }
    setStatus(`Ready · media-codec-rs v${state.wasmVersion ?? '1.1.0'} (local WASM)`);
  } catch (err) {
    setStatus(`Error: ${err.message}`, true);
  } finally {
    el('runBtn').disabled = false;
  }
}

function bindEvents() {
  el('langToggle').addEventListener('click', () => {
    state.lang = state.lang === 'zh' ? 'en' : 'zh';
    applyLang();
  });

  const drop = el('dropZone');
  const fileInput = el('fileInput');
  drop.addEventListener('click', () => fileInput.click());
  drop.addEventListener('dragover', (e) => {
    e.preventDefault();
    drop.classList.add('dragover');
  });
  drop.addEventListener('dragleave', () => drop.classList.remove('dragover'));
  drop.addEventListener('drop', async (e) => {
    e.preventDefault();
    drop.classList.remove('dragover');
    const file = e.dataTransfer.files?.[0];
    if (file) await loadImageBytes(new Uint8Array(await file.arrayBuffer()), file.name);
  });
  fileInput.addEventListener('change', async () => {
    const file = fileInput.files?.[0];
    if (file) await loadImageBytes(new Uint8Array(await file.arrayBuffer()), file.name);
  });

  document.querySelectorAll('[data-sample]').forEach((btn) => {
    btn.addEventListener('click', async () => {
      document.querySelectorAll('[data-sample]').forEach((b) => b.classList.remove('active'));
      btn.classList.add('active');
      const { bytes, name } = await generateSamplePng(btn.dataset.sample);
      await loadImageBytes(bytes, name);
    });
  });

  document.querySelectorAll('.tab').forEach((tab) => {
    tab.addEventListener('click', () => {
      document.querySelectorAll('.tab').forEach((t) => t.classList.remove('active'));
      tab.classList.add('active');
      state.mode = tab.dataset.mode;
      syncControlVisibility();
      runProcess();
    });
  });

  [
    ['qualityInput', 'qualityVal'],
    ['minSsimInput', 'minSsimVal'],
    ['pngColorsInput', 'pngColorsVal'],
    ['pngDitherInput', 'pngDitherVal'],
    ['avifSpeedInput', 'avifSpeedVal'],
    ['blurDivInput', 'blurDivVal'],
  ].forEach(([inputId, labelId]) => {
    el(inputId).addEventListener('input', () => {
      el(labelId).textContent = el(inputId).value;
    });
  });

  ['formatSelect', 'budgetMode', 'showOverlayCheck'].forEach((id) => {
    el(id).addEventListener('change', syncControlVisibility);
  });

  el('aspectSelect').addEventListener('change', async () => {
    if (state.sourceBytes) {
      const { info } = await callWorker('inspect', {
        bytes: state.sourceBytes,
        aspectRatio: parseFloat(el('aspectSelect').value) || 1.0,
      });
      state.inspectInfo = info;
      renderOverlay();
      if (state.mode === 'crop') await runProcess();
    }
  });

  el('runBtn').addEventListener('click', runProcess);
  el('downloadBtn').addEventListener('click', () => {
    if (!state.outputUrl) return;
    const a = document.createElement('a');
    a.href = state.outputUrl;
    a.download = state.outputName;
    a.click();
  });
}

(async function boot() {
  applyLang();
  syncControlVisibility();
  setupSlider();
  bindEvents();
  try {
    const info = await callWorker('init', {});
    state.wasmVersion = info.version;
    setStatus(`Loaded WASM v${info.version}`);
    document.querySelector('[data-sample="gradient"]').classList.add('active');
    const sample = await generateSamplePng('gradient');
    await loadImageBytes(sample.bytes, sample.name);
  } catch (err) {
    setStatus(`WASM init failed: ${err.message}`, true);
  }
})();
