import { buildZipBlob } from './zip.js';

const I18N = {
  zh: {
    subtitle: '纯本地 WebAssembly 图像压缩、批量打包 ZIP、隐私体检与智能裁切实验室',
    privacy: '100% 本地 WASM · 零上传',
    releases: '下载 Releases',
    sourceLabel: '输入图片（支持多选）',
    dropHint: '拖拽或点击选择一张或多张 PNG / JPEG / WebP / BMP / TIFF',
    sampleGradient: '渐变透明卡片',
    samplePortrait: '暖色人像构图',
    sampleLandscape: '高细节风景',
    modeCompress: '压缩',
    modeBatch: '批量 ZIP',
    modeCrop: '智能裁切',
    modeBlur: '打码',
    formatLabel: '输出格式',
    budgetLabel: '压缩策略',
    budgetQuality: '固定画质 (Quality)',
    budgetTargetKb: '目标体积 (Target KB)',
    budgetMinSsim: '感知画质 (Min SSIMULACRA2)',
    qualityLabel: '画质',
    targetKbLabel: '目标上限 (KiB)',
    maxSideLabel: '最长边上限 (0 = 原图)',
    jpegProgressive: '渐进式 JPEG + 优化霍夫曼表',
    pngColorsLabel: '调色板色数',
    pngDitherLabel: 'Floyd-Steinberg 抖动',
    avifSpeedLabel: 'AVIF 编码速度 (1=最小, 10=最快)',
    autoOrient: 'EXIF 自动扶正',
    iccSrgb: 'ICC 转 sRGB (防 P3 发灰)',
    trimLabel: '自动裁切纯色/透明白边 (--trim)',
    trimFuzzLabel: '白边容差 (fuzz)',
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
    privacyTitle: '隐私与元数据体检 + 感知哈希 (EXIF / GPS / ICC / pHash)',
    batchTitle: '批量压缩队列（多线程本地 Web Workers）',
    batchEmpty: '拖入多张图片即可并发压缩、自动检测相似图（pHash），并一键打包 ZIP 下载',
    batchReprocess: '按当前参数重压',
    batchClear: '清空',
    batchZip: '下载全部 (.zip)',
  },
  en: {
    subtitle: 'Local-only WASM image compressor, ZIP batcher, privacy auditor & smart crop lab',
    privacy: '100% Local WASM · Zero Upload',
    releases: 'Releases',
    sourceLabel: 'Source Images (Multi-Select)',
    dropHint: 'Drop or click to pick one or more PNG / JPEG / WebP / BMP / TIFF',
    sampleGradient: 'Alpha Gradient Card',
    samplePortrait: 'Warm Portrait',
    sampleLandscape: 'Detailed Landscape',
    modeCompress: 'Compress',
    modeBatch: 'Batch ZIP',
    modeCrop: 'Crop',
    modeBlur: 'Blur',
    formatLabel: 'Output Format',
    budgetLabel: 'Budget Mode',
    budgetQuality: 'Quality',
    budgetTargetKb: 'Target Size (KiB)',
    budgetMinSsim: 'Min SSIMULACRA2',
    qualityLabel: 'Quality',
    targetKbLabel: 'Target Ceiling (KiB)',
    maxSideLabel: 'Max Longest Side (0 = keep)',
    jpegProgressive: 'Progressive JPEG + Optimized Huffman',
    pngColorsLabel: 'Palette Colors',
    pngDitherLabel: 'Floyd-Steinberg Dither',
    avifSpeedLabel: 'AVIF Speed (1=smallest, 10=fastest)',
    autoOrient: 'EXIF Auto-Orient',
    iccSrgb: 'ICC → sRGB (Wide Gamut Fix)',
    trimLabel: 'Auto-Trim Uniform/Alpha Border',
    trimFuzzLabel: 'Trim Tolerance (fuzz)',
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
    privacyTitle: 'Privacy & Metadata Audit + Perceptual Hash (EXIF / GPS / ICC / pHash)',
    batchTitle: 'Batch Queue (Parallel Local Web Workers)',
    batchEmpty: 'Drop multiple images to compress in parallel, flag near-duplicates (pHash), and download as ZIP',
    batchReprocess: 'Re-process All',
    batchClear: 'Clear',
    batchZip: 'Download All (.zip)',
  },
};

class WorkerPool {
  constructor(size) {
    this.workers = [];
    this.nextId = 0;
    this.pending = new Map();
    this.rr = 0;
    for (let i = 0; i < size; i++) {
      const w = new Worker('./worker.js', { type: 'module' });
      w.onmessage = (ev) => {
        const { id, ok, result, error } = ev.data;
        const entry = this.pending.get(id);
        if (!entry) return;
        this.pending.delete(id);
        if (ok) entry.resolve(result);
        else entry.reject(new Error(error));
      };
      this.workers.push(w);
    }
  }

  call(type, payload, workerIdx = null) {
    const w = this.workers[workerIdx ?? (this.rr++ % this.workers.length)];
    return new Promise((resolve, reject) => {
      const id = ++this.nextId;
      this.pending.set(id, { resolve, reject });
      w.postMessage({ id, type, payload });
    });
  }
}

const poolSize = Math.min(4, Math.max(2, navigator.hardwareConcurrency || 2));
const pool = new WorkerPool(poolSize);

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
  batch: [],
};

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
  const isJpeg = fmtVal === 'jpeg';
  const isBatch = state.mode === 'batch';

  el('batchPanel').classList.toggle('hidden', !isBatch);
  el('singleView').classList.toggle('hidden', isBatch);
  el('encodeControls').classList.toggle('hidden', state.mode === 'blur');
  el('cropControls').classList.toggle('hidden', state.mode !== 'crop');
  el('blurControls').classList.toggle('hidden', state.mode !== 'blur');

  el('budgetRow').classList.toggle('hidden', isLossless);
  el('qualityRow').classList.toggle('hidden', isLossless || budget !== 'quality');
  el('targetKbRow').classList.toggle('hidden', isLossless || budget !== 'target_kb');
  el('minSsimRow').classList.toggle('hidden', isLossless || budget !== 'min_ssim' || isAvif);
  el('jpegExtras').classList.toggle('hidden', !isJpeg);
  el('pngExtras').classList.toggle('hidden', !isPngQuant);
  el('avifExtras').classList.toggle('hidden', !isAvif);
  el('trimFuzzRow').classList.toggle('hidden', !el('trimCheck').checked);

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

function collectProcessOptions(overrideMode = null) {
  const { format, lossless } = parseFormatSelection();
  const budget = el('budgetMode').value;
  const targetKb = !lossless && budget === 'target_kb' ? parseInt(el('targetKbInput').value, 10) || 0 : 0;
  const minSsim = !lossless && budget === 'min_ssim' && format !== 'avif'
    ? parseFloat(el('minSsimInput').value) || 0
    : 0;
  return {
    mode: overrideMode ?? (state.mode === 'batch' ? 'compress' : state.mode),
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
    jpegProgressive: el('progressiveCheck').checked,
    trim: el('trimCheck').checked,
    trimFuzz: parseInt(el('trimFuzzInput').value, 10) || 4,
    aspectRatio: parseFloat(el('aspectSelect').value) || 1.0,
    blurMode: parseInt(el('blurModeSelect').value, 10) || 0,
    blurDiv: parseFloat(el('blurDivInput').value) || 16,
  };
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

function renderPrivacyAudit(info) {
  const box = el('privacyBadges');
  box.innerHTML = '';
  const meta = info.metadata;
  const addPill = (text, cls) => {
    const s = document.createElement('span');
    s.className = `pill ${cls}`;
    s.textContent = text;
    box.appendChild(s);
  };

  if (meta?.exif?.has_gps) {
    const coords = meta.exif.gps_lat != null && meta.exif.gps_lon != null
      ? ` (${meta.exif.gps_lat.toFixed(4)}, ${meta.exif.gps_lon.toFixed(4)})`
      : '';
    addPill(`GPS Embedded${coords} → stripped`, 'pill-risk');
  }
  if (meta?.exif?.make || meta?.exif?.model) {
    addPill(`Camera EXIF: ${[meta.exif.make, meta.exif.model].filter(Boolean).join(' ')} → stripped`, 'pill-warn');
  }
  if (meta?.exif?.orientation && meta.exif.orientation !== 1) {
    addPill(`EXIF Orientation=${meta.exif.orientation}`, 'pill-warn');
  }
  if (meta?.png_text_keys?.length) {
    addPill(`PNG Text: ${meta.png_text_keys.join(', ')} → stripped`, 'pill-warn');
  }
  if (meta?.icc?.present) {
    addPill(
      meta.icc.is_wide_gamut
        ? `Wide-Gamut ICC (${meta.icc.description || 'unnamed'}) → sRGB`
        : `ICC (${meta.icc.description || 'sRGB'})`,
      meta.icc.is_wide_gamut ? 'pill-warn' : 'pill-clean',
    );
  }
  if (meta?.motion_flavor) {
    addPill(`Motion Photo (${meta.motion_flavor})`, 'pill-warn');
  }
  if (!meta?.has_privacy_risk && !meta?.icc?.is_wide_gamut) {
    addPill('Privacy Clean (no GPS / EXIF / text leaks)', 'pill-clean');
  }

  el('pHashVal').textContent = info.phash_hex || '—';
  el('dHashVal').textContent = info.dhash_hex || '—';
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
    ctx.fillText('Progressive JPEG · Trim · pHash · Batch ZIP', 96, 272);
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
    const { info, thumbhashPng } = await pool.call('inspect', { bytes, aspectRatio }, 0);
    state.inspectInfo = info;
    el('dimBadge').textContent = `${info.width}×${info.height} · ${info.kind}`;
    el('iccNote').textContent = info.has_icc
      ? `ICC: ${info.metadata?.icc?.description || 'embedded'} (${info.metadata?.icc?.is_wide_gamut ? 'wide gamut → sRGB' : 'sRGB'}).`
      : 'No embedded ICC profile (assumed sRGB).';
    renderSwatches(info.palette);
    renderPrivacyAudit(info);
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
  if (state.mode === 'batch') {
    await runBatchQueue();
    return;
  }
  if (!state.sourceBytes) return;
  const opts = collectProcessOptions();
  el('runBtn').disabled = true;
  setStatus(state.lang === 'zh' ? 'WASM 计算中…' : 'Encoding in WASM…');
  try {
    const res = await pool.call('process', { bytes: state.sourceBytes, ...opts }, 0);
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
    } else if (opts.format === 'avif') {
      el('mSsim').textContent = 'N/A';
      el('mGrade').textContent = 'AV1 decode unavailable in WASM';
    } else {
      el('mSsim').textContent = opts.trim ? 'Trimmed' : '—';
      el('mGrade').textContent = opts.trim ? 'Dimensions changed' : '—';
    }
    setStatus(`Ready · media-codec-rs v${state.wasmVersion ?? '1.2.0'} (local WASM)`);
  } catch (err) {
    setStatus(`Error: ${err.message}`, true);
  } finally {
    el('runBtn').disabled = false;
  }
}

async function detectBatchDuplicates() {
  const hashes = state.batch.map((item) => item.phashHex);
  state.batch.forEach((item) => { item.duplicateOf = null; });
  for (let i = 0; i < hashes.length; i++) {
    if (!hashes[i]) continue;
    for (let j = i + 1; j < hashes.length; j++) {
      if (!hashes[j]) continue;
      try {
        const { dist } = await pool.call('distance', { a: hashes[i], b: hashes[j] }, 0);
        if (dist <= 6) {
          state.batch[j].duplicateOf = `${state.batch[i].name} (dist=${dist})`;
        }
      } catch {
        // ignore invalid hash
      }
    }
  }
}

function renderBatchList() {
  const list = el('batchList');
  list.innerHTML = '';
  let beforeSum = 0;
  let afterSum = 0;
  let doneCount = 0;

  for (const item of state.batch) {
    beforeSum += item.bytes.length;
    if (item.status === 'ok') {
      afterSum += item.outBytes.length;
      doneCount++;
    }
    const row = document.createElement('div');
    row.className = 'batch-item';
    const saved = item.status === 'ok'
      ? (1 - item.outBytes.length / Math.max(1, item.bytes.length)) * 100
      : 0;
    const dupBadge = item.duplicateOf
      ? `<span class="pill pill-warn">≈ dup of ${item.duplicateOf}</span>`
      : '';
    const statusText = item.status === 'ok'
      ? `${fmtBytes(item.bytes.length)} → ${fmtBytes(item.outBytes.length)} <span class="batch-saved">${saved >= 0 ? '-' : '+'}${Math.abs(saved).toFixed(1)}%</span> · ${item.elapsedMs.toFixed(0)} ms`
      : item.status === 'error'
        ? `<span style="color:var(--danger)">${item.error}</span>`
        : `${fmtBytes(item.bytes.length)} · ${item.status}…`;
    row.innerHTML = `
      <img class="batch-thumb checkerboard" src="${item.previewUrl}" alt="">
      <div class="batch-info">
        <span class="batch-name">${item.name}</span>
        <div class="batch-stats">${statusText}${dupBadge}</div>
      </div>
      <button class="btn btn-ghost btn-dl" type="button" ${item.status === 'ok' ? '' : 'disabled'}>↓</button>
    `;
    row.addEventListener('click', (e) => {
      if (e.target.closest('.btn-dl')) {
        e.stopPropagation();
        if (item.status !== 'ok') return;
        const a = document.createElement('a');
        a.href = URL.createObjectURL(new Blob([item.outBytes], { type: item.outMime }));
        a.download = item.outName;
        a.click();
        return;
      }
      // Switch to single-view compare slider for this item
      switchMode('compress');
      loadImageBytes(item.bytes, item.name);
    });
    list.appendChild(row);
  }

  const hasItems = state.batch.length > 0;
  el('batchReprocessBtn').disabled = !hasItems;
  el('batchClearBtn').disabled = !hasItems;
  el('batchZipBtn').disabled = doneCount === 0;
  if (!hasItems) {
    el('batchSummary').textContent = I18N[state.lang].batchEmpty;
  } else {
    const pct = beforeSum > 0 && doneCount > 0 ? (1 - afterSum / beforeSum) * 100 : 0;
    const dupCount = state.batch.filter((i) => i.duplicateOf).length;
    el('batchSummary').textContent =
      `${doneCount}/${state.batch.length} done · ${fmtBytes(beforeSum)} → ${fmtBytes(afterSum)} (${pct >= 0 ? '-' : '+'}${Math.abs(pct).toFixed(1)}%)` +
      (dupCount > 0 ? ` · ${dupCount} near-duplicate(s) flagged` : '');
  }
}

async function runBatchQueue() {
  if (!state.batch.length) return;
  const opts = collectProcessOptions('compress');
  setStatus(`Processing ${state.batch.length} image(s) across ${poolSize} workers…`);
  state.batch.forEach((item) => { item.status = 'queued'; });
  renderBatchList();

  let cursor = 0;
  const runWorkerLoop = async (workerIdx) => {
    while (cursor < state.batch.length) {
      const idx = cursor++;
      const item = state.batch[idx];
      item.status = 'encoding';
      renderBatchList();
      try {
        const res = await pool.call(
          'process',
          { bytes: item.bytes, ...opts, skipSsim: true, computeHash: true },
          workerIdx,
        );
        item.outBytes = new Uint8Array(res.buffer);
        item.outMime = res.mime;
        item.outName = `${item.name.replace(/\.[^.]+$/, '')}.${res.ext}`;
        item.elapsedMs = res.elapsedMs;
        item.phashHex = res.phashHex;
        item.status = 'ok';
      } catch (err) {
        item.error = err.message;
        item.status = 'error';
      }
      renderBatchList();
    }
  };

  await Promise.all(
    Array.from({ length: Math.min(poolSize, state.batch.length) }, (_, i) => runWorkerLoop(i)),
  );
  await detectBatchDuplicates();
  renderBatchList();
  setStatus(`Batch complete · ${state.batch.length} image(s) processed locally`);
}

function enqueueFiles(fileList) {
  const files = Array.from(fileList || []);
  if (!files.length) return;
  Promise.all(
    files.map(async (f) => ({
      name: f.name,
      bytes: new Uint8Array(await f.arrayBuffer()),
      previewUrl: URL.createObjectURL(f),
      status: 'queued',
      outBytes: null,
      outMime: null,
      outName: null,
      elapsedMs: 0,
      phashHex: null,
      duplicateOf: null,
    })),
  ).then(async (items) => {
    if (files.length === 1 && state.mode !== 'batch') {
      await loadImageBytes(items[0].bytes, items[0].name);
      return;
    }
    state.batch.push(...items);
    switchMode('batch');
    await runBatchQueue();
  });
}

function switchMode(mode) {
  state.mode = mode;
  document.querySelectorAll('.tab').forEach((t) => {
    t.classList.toggle('active', t.dataset.mode === mode);
  });
  syncControlVisibility();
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
  drop.addEventListener('drop', (e) => {
    e.preventDefault();
    drop.classList.remove('dragover');
    enqueueFiles(e.dataTransfer.files);
  });
  fileInput.addEventListener('change', () => {
    enqueueFiles(fileInput.files);
    fileInput.value = '';
  });

  document.querySelectorAll('[data-sample]').forEach((btn) => {
    btn.addEventListener('click', async () => {
      document.querySelectorAll('[data-sample]').forEach((b) => b.classList.remove('active'));
      btn.classList.add('active');
      if (state.mode === 'batch') switchMode('compress');
      const { bytes, name } = await generateSamplePng(btn.dataset.sample);
      await loadImageBytes(bytes, name);
    });
  });

  document.querySelectorAll('.tab').forEach((tab) => {
    tab.addEventListener('click', () => {
      switchMode(tab.dataset.mode);
      if (tab.dataset.mode !== 'batch') runProcess();
      else renderBatchList();
    });
  });

  [
    ['qualityInput', 'qualityVal'],
    ['minSsimInput', 'minSsimVal'],
    ['pngColorsInput', 'pngColorsVal'],
    ['pngDitherInput', 'pngDitherVal'],
    ['avifSpeedInput', 'avifSpeedVal'],
    ['blurDivInput', 'blurDivVal'],
    ['trimFuzzInput', 'trimFuzzVal'],
  ].forEach(([inputId, labelId]) => {
    el(inputId).addEventListener('input', () => {
      el(labelId).textContent = el(inputId).value;
    });
  });

  ['formatSelect', 'budgetMode', 'showOverlayCheck', 'trimCheck'].forEach((id) => {
    el(id).addEventListener('change', syncControlVisibility);
  });

  el('aspectSelect').addEventListener('change', async () => {
    if (state.sourceBytes && state.mode !== 'batch') {
      const { info } = await pool.call(
        'inspect',
        { bytes: state.sourceBytes, aspectRatio: parseFloat(el('aspectSelect').value) || 1.0 },
        0,
      );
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

  el('batchReprocessBtn').addEventListener('click', runBatchQueue);
  el('batchClearBtn').addEventListener('click', () => {
    state.batch.forEach((item) => URL.revokeObjectURL(item.previewUrl));
    state.batch = [];
    renderBatchList();
  });
  el('batchZipBtn').addEventListener('click', () => {
    const entries = state.batch
      .filter((i) => i.status === 'ok')
      .map((i, idx) => ({ name: `${idx + 1}_${i.outName}`, bytes: i.outBytes }));
    if (!entries.length) return;
    const zipBlob = buildZipBlob(entries);
    const a = document.createElement('a');
    a.href = URL.createObjectURL(zipBlob);
    a.download = 'media-codec-batch.zip';
    a.click();
  });
}

(async function boot() {
  applyLang();
  syncControlVisibility();
  setupSlider();
  bindEvents();
  try {
    const info = await pool.call('init', {}, 0);
    state.wasmVersion = info.version;
    setStatus(`Loaded WASM v${info.version} (${poolSize} workers ready)`);
    document.querySelector('[data-sample="gradient"]').classList.add('active');
    const sample = await generateSamplePng('gradient');
    await loadImageBytes(sample.bytes, sample.name);
  } catch (err) {
    setStatus(`WASM init failed: ${err.message}`, true);
  }
})();
