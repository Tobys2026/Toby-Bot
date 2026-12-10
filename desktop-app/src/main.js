// Elements
const chatContainer = document.getElementById("chat-container");
const chatForm = document.getElementById("chat-form");
const chatInput = document.getElementById("chat-input");
const sendBtn = document.getElementById("send-btn");
const stopResponseBtn = document.getElementById("stop-response-btn");
const micBtn = document.getElementById("mic-btn");
let isGeneratingAi = false;
const modelSelect = document.getElementById("model-select");
const refreshModelsBtn = document.getElementById("refresh-models-btn");
const voiceSelect = document.getElementById("voice-select");
const autoSpeakToggle = document.getElementById("auto-speak-toggle");
const stopSpeechBtn = document.getElementById("stop-speech-btn");
const recordingBanner = document.getElementById("recording-banner");
const workspaceViews = document.getElementById("workspace-views");
const terminalModelBadge = document.getElementById("terminal-model-badge");
const termClearBtn = document.getElementById("term-clear-btn");
const termRestartBtn = document.getElementById("term-restart-btn");
const openContextBtn = document.getElementById("open-context-btn");
const contextCountBadge = document.getElementById("context-count-badge");
const contextModal = document.getElementById("context-modal");
const contextModalCloseBtn = document.getElementById("context-modal-close-btn");
const contextModalDoneBtn = document.getElementById("context-modal-done-btn");
const userFactsList = document.getElementById("user-facts-list");
const memoryFactsList = document.getElementById("memory-facts-list");
const newUserFactInput = document.getElementById("new-user-fact-input");
const addUserFactBtn = document.getElementById("add-user-fact-btn");
const newMemoryFactInput = document.getElementById("new-memory-fact-input");
const addMemoryFactBtn = document.getElementById("add-memory-fact-btn");
const rawEditorSelect = document.getElementById("raw-editor-select");
const rawContextTextarea = document.getElementById("raw-context-textarea");
const saveRawContextBtn = document.getElementById("save-raw-context-btn");
const soulDirectivesContent = document.getElementById("soul-directives-content");
const userFactsTabCount = document.getElementById("user-facts-tab-count");
const memoryFactsTabCount = document.getElementById("memory-facts-tab-count");
const learningToast = document.getElementById("learning-toast");
const toastFactText = document.getElementById("toast-fact-text");
const toastCloseBtn = document.getElementById("toast-close-btn");

const messages = [];
let isIncognito = false;
const volatileIncognitoMessages = [];
let persistentSavedMessages = [];
let isRecording = false;
let isSpeaking = false;
let term = null;
let fitAddon = null;

// Helper for invoking Tauri IPC safely
async function invokeTauri(cmd, args = {}) {
  if (window.__TAURI__ && window.__TAURI__.core) {
    return await window.__TAURI__.core.invoke(cmd, args);
  }
  console.warn("Tauri IPC not available, providing browser fallback for:", cmd);
  if (cmd === "get_models") {
    return [
      {
        name: "gemma4:26b",
        display_name: "Gemma 4 26b",
        size: 18604148513,
        parameter_size: "25.2B",
        quantization: "Q4_K_M",
        family: "gemma4",
      },
      {
        name: "gemma4:e4b",
        display_name: "Gemma 4 e4b",
        size: 9608350718,
        parameter_size: "8.0B",
        quantization: "Q4_K_M",
        family: "gemma4",
      },
    ];
  }
  if (cmd === "check_ollama_status") {
    return {
      is_online: true,
      version: "0.34.4",
      installed_count: 2,
      total_size_bytes: 28212499231,
      error: null,
    };
  }
  if (cmd === "uninstall_model") {
    return `Model '${args.model}' uninstalled successfully from system.`;
  }
  if (cmd === "install_model") {
    return `Model '${args.model}' installed successfully.`;
  }
  if (cmd === "cancel_install_model") {
    return "Model installation cancelled";
  }
  if (cmd === "switch_model") {
    return `Model switched to ${args.newModel}`;
  }
  if (cmd === "get_voices") {
    return [
      { id: "af_heart", name: "Heart (US Female - Default)", category: "Female" },
      { id: "am_adam", name: "Adam (US Male)", category: "Male" },
    ];
  }
  if (cmd === "get_personal_context") {
    return {
      user_profile: "# User profile",
      agent_memory: "# Memory",
      soul_directives: "Toby Bot",
      user_facts: ["Linux RTX 5070 workstation"],
      memory_facts: ["Ollama port 11434"],
      updated_at: new Date().toISOString(),
      path: "~/.hermes/memories/USER.md",
    };
  }
  return null;
}

let isLoadingModels = false;

// -------------------------------------------------------------
// Spectrum waveform shown while a reply is generating
// -------------------------------------------------------------
function spectrumColor(hue, alpha) {
  const h = ((hue % 360) + 360) % 360;
  // Dim yellow-greens slightly so every hue reads at a similar brightness
  const bump = Math.exp(-(((h - 95) / 45) ** 2));
  return `hsla(${h.toFixed(1)}, 90%, ${(68 - bump * 10).toFixed(1)}%, ${alpha})`;
}

class SpectrumWaveVisualizer {
  constructor(canvas, host) {
    this.canvas = canvas;
    this.host = host;
    this.ctx = canvas.getContext("2d", { alpha: true });
    this.rafId = null;
    this.lastTime = performance.now();
    this.energy = 0.4;
    this.hue = Math.random() * 360;
    this.phase1 = 0;
    this.phase2 = 0;
    this.phase3 = 0;
    this.isDamping = false;
    this.amp = 0;
    this.particles = Array.from({ length: 14 }, (_, i) => ({
      x: Math.random(),
      speed: 0.12 + Math.random() * 0.2,
      radius: 1.1 + Math.random() * 1.4,
      hueOffset: (i / 14) * 360,
      wave: i % 2,
    }));

    this.resize();
    this.resizeObserver = new ResizeObserver(() => this.resize());
    this.resizeObserver.observe(canvas);
  }

  resize() {
    const rect = this.canvas.getBoundingClientRect();
    const dpr = window.devicePixelRatio || 1;
    this.width = Math.max(rect.width || 480, 120);
    this.height = Math.max(rect.height || 64, 24);
    this.canvas.width = Math.floor(this.width * dpr);
    this.canvas.height = Math.floor(this.height * dpr);
    this.ctx.setTransform(dpr, 0, 0, dpr, 0, 0);

    // Alpha masks applied after drawing so everything dissolves toward every edge
    const fadeX = Math.min(this.width * 0.1, 80);
    this.fadeH = this.ctx.createLinearGradient(0, 0, this.width, 0);
    this.fadeH.addColorStop(0, "rgba(0,0,0,0)");
    this.fadeH.addColorStop(fadeX / this.width, "rgba(0,0,0,1)");
    this.fadeH.addColorStop(1 - fadeX / this.width, "rgba(0,0,0,1)");
    this.fadeH.addColorStop(1, "rgba(0,0,0,0)");
    this.fadeV = this.ctx.createLinearGradient(0, 0, 0, this.height);
    this.fadeV.addColorStop(0, "rgba(0,0,0,0)");
    this.fadeV.addColorStop(0.1, "rgba(0,0,0,0.6)");
    this.fadeV.addColorStop(0.22, "rgba(0,0,0,1)");
    this.fadeV.addColorStop(0.78, "rgba(0,0,0,1)");
    this.fadeV.addColorStop(0.9, "rgba(0,0,0,0.6)");
    this.fadeV.addColorStop(1, "rgba(0,0,0,0)");
  }

  impulse(count = 1) {
    this.energy = Math.min(this.energy + 0.25 * Math.min(count, 4), 3.2);
  }

  start() {
    if (this.rafId) return;
    this.lastTime = performance.now();
    const loop = (now) => {
      const dt = Math.min((now - this.lastTime) / 1000, 0.05);
      this.lastTime = now;
      this.render(dt);
      if (!this.isDamping || this.amp > 0.01) {
        this.rafId = requestAnimationFrame(loop);
      } else {
        this.stop();
      }
    };
    this.rafId = requestAnimationFrame(loop);
  }

  gradient(hueStart, spread, alpha) {
    const g = this.ctx.createLinearGradient(0, 0, this.width, 0);
    for (let i = 0; i <= 6; i++) {
      g.addColorStop(i / 6, spectrumColor(hueStart + (spread * i) / 6, alpha));
    }
    return g;
  }

  wave(step, fn) {
    const { ctx, width } = this;
    ctx.beginPath();
    for (let x = 0; x <= width; x += step) {
      const t = x / width;
      const y = fn(x, Math.sin(t * Math.PI));
      if (x === 0) ctx.moveTo(x, y);
      else ctx.lineTo(x, y);
    }
  }

  render(dt) {
    const { ctx, width, height } = this;
    ctx.clearRect(0, 0, width, height);

    const target = this.isDamping ? 0 : 1;
    this.amp += (target - this.amp) * Math.min(dt * (this.isDamping ? 7 : 5), 1);
    this.energy += (0.35 - this.energy) * Math.min(dt * 3.2, 1);

    // Full spectrum roughly every 7s at rest, faster while tokens stream in
    this.hue = (this.hue + dt * (50 + this.energy * 70)) % 360;
    this.host?.style.setProperty("--gen-hue", this.hue.toFixed(1));

    const speed = 1.4 + this.energy * 2.0;
    this.phase1 += dt * speed * 2.5;
    this.phase2 += dt * speed * 1.7;
    this.phase3 += dt * speed * 3.4;

    const midY = height / 2;
    // Soft-limit the swing: peaks compress smoothly (tanh) instead of running off the canvas.
    // 1.35 = primary wave's peak factor (main sine + 0.35 overtone); 8px leaves room for the glow.
    const limit = Math.max(height / 2 - 8, 4) / 1.35;
    const raw = (6 + this.energy * 9) * this.amp;
    const amp = limit * Math.tanh(raw / limit);
    const primaryY = (x, env) =>
      midY + (Math.sin(x * 0.02 + this.phase1) * amp + Math.sin(x * 0.045 - this.phase3) * amp * 0.35) * env;
    const harmonicY = (x, env) => midY + Math.sin(x * 0.024 + this.phase2) * amp * 0.8 * env;

    ctx.save();
    ctx.globalCompositeOperation = "lighter";
    ctx.lineCap = "round";
    ctx.lineJoin = "round";

    // Harmonic, offset a third of the wheel from the primary
    this.wave(3, harmonicY);
    ctx.strokeStyle = this.gradient(this.hue + 120, 200, 0.55);
    ctx.lineWidth = 1.4;
    ctx.stroke();

    // Ripple on the opposite side of the wheel, fades in with energy
    const rippleAlpha = Math.min(Math.max((this.energy - 0.45) * 0.9, 0), 0.6);
    if (rippleAlpha > 0.02) {
      this.wave(4, (x, env) => midY + Math.sin(x * 0.05 + this.phase3) * amp * 0.45 * env);
      ctx.strokeStyle = this.gradient(this.hue + 240, 160, rippleAlpha);
      ctx.lineWidth = 1.1;
      ctx.stroke();
    }

    // Primary: wide soft pass for glow, then a crisp pass on top
    this.wave(2, primaryY);
    ctx.strokeStyle = this.gradient(this.hue, 240, 0.16);
    ctx.lineWidth = 7;
    ctx.stroke();
    ctx.strokeStyle = this.gradient(this.hue, 240, 0.95);
    ctx.lineWidth = 2;
    ctx.stroke();

    // Particles ride the waves, coloured by the spectrum at their position
    for (const p of this.particles) {
      p.x += dt * p.speed * (1 + this.energy * 0.6);
      if (p.x > 1) p.x -= 1;
      const x = p.x * width;
      const env = Math.sin(p.x * Math.PI);
      const y = p.wave === 0 ? primaryY(x, env) : harmonicY(x, env);
      const r = p.radius * (0.8 + this.energy * 0.3) * (0.4 + env * 0.6);
      ctx.fillStyle = spectrumColor(this.hue + p.x * 240 + p.hueOffset * 0.25, 0.9 * this.amp);
      ctx.beginPath();
      ctx.arc(x, y, r, 0, Math.PI * 2);
      ctx.fill();
    }

    ctx.globalCompositeOperation = "destination-in";
    ctx.fillStyle = this.fadeV;
    ctx.fillRect(0, 0, width, height);
    ctx.fillStyle = this.fadeH;
    ctx.fillRect(0, 0, width, height);
    ctx.restore();
  }

  dampenAndStop() {
    this.isDamping = true;
  }

  stop() {
    if (this.rafId) {
      cancelAnimationFrame(this.rafId);
      this.rafId = null;
    }
    this.resizeObserver?.disconnect();
    this.ctx.clearRect(0, 0, this.width, this.height);
  }
}

// -------------------------------------------------------------
// 1. Model Selection, Visibility, Installation & Management
// -------------------------------------------------------------
let installedModels = [];
let hiddenModels = JSON.parse(localStorage.getItem("hermes_hidden_models") || "[]");
let currentActiveModel = localStorage.getItem("hermes_selected_model") || "gemma4:e4b";
let activePullModel = null;
let currentInstalledFilter = "all";
let installedSearchQuery = "";
let uninstallTargetModel = null;

const RECOMMENDED_CATALOG = [
  {
    tag: "gemma4:e4b",
    title: "Gemma 4 e4b",
    role: "Default",
    roleClass: "default-badge",
    family: "Gemma 4",
    params: "8.0B",
    quant: "Q4_K_M",
    size: "9.6 GB",
    vram: "~9.8 GB VRAM",
    desc: "Ultra-fast executor for agent loops, file inspection, and shell automation with multimodal vision/audio capability.",
  },
  {
    tag: "gemma4:26b",
    title: "Gemma 4 26b",
    role: "Reasoning Planner",
    roleClass: "reasoning-badge",
    family: "Gemma 4",
    params: "25.2B",
    quant: "Q4_K_M",
    size: "18.6 GB",
    vram: "Offloaded VRAM + DDR5",
    desc: "High-reasoning architecture planner with integrated <|think|> chain-of-thought for complex refactoring.",
  },
  {
    tag: "phi4-mini",
    title: "Phi-4-mini (Microsoft)",
    role: "Light Assistant",
    roleClass: "fast-badge",
    family: "Phi-4",
    params: "3.8B",
    quant: "Q4_K_M",
    size: "2.5 GB",
    vram: "~3 GB VRAM",
    desc: "Microsoft's compact instruct model with native tool calling. Fast, low-VRAM option for quick agent tasks.",
  },
  {
    tag: "llama3.2:3b",
    title: "Llama 3.2 3B",
    role: "Ultra-Lightweight",
    roleClass: "default-badge",
    family: "Llama 3.2",
    params: "3.2B",
    quant: "Q4_K_M",
    size: "2.0 GB",
    vram: "~2.8 GB VRAM",
    desc: "Instant latency subagent model. Perfect for quick classifications, summaries, and low-footprint background tasks.",
  },
  {
    tag: "phi3.5:3.8b",
    title: "Phi 3.5 Mini 3.8B",
    role: "Compact Assistant",
    roleClass: "default-badge",
    family: "Phi 3.5",
    params: "3.8B",
    quant: "Q4_K_M",
    size: "2.2 GB",
    vram: "~3.0 GB VRAM",
    desc: "High quality small language model with strong reasoning, instruction following, and multilingual support.",
  },
  {
    tag: "mistral:7b",
    title: "Mistral 7B Instruct v0.3",
    role: "General Assistant",
    roleClass: "fast-badge",
    family: "Mistral",
    params: "7.2B",
    quant: "Q4_0",
    size: "4.1 GB",
    vram: "~5.1 GB VRAM",
    desc: "Reliable, high-throughput general purpose model supporting function calling, code, and conversational balance.",
  },
];

function formatBytes(bytes) {
  if (!bytes || isNaN(bytes)) return "N/A";
  const gb = bytes / (1024 * 1024 * 1024);
  return `${gb.toFixed(1)} GB`;
}

let noticeTimer = null;
function showToastNotification(text) {
  if (learningToast && toastFactText) {
    const titleEl = document.getElementById("toast-title");
    const undoBtn = document.getElementById("toast-undo-btn");
    if (titleEl) titleEl.textContent = "";
    if (undoBtn) undoBtn.style.display = "none";
    toastFactText.textContent = text;
    learningToast.style.display = "flex";
    clearTimeout(noticeTimer);
    noticeTimer = setTimeout(() => {
      if (learningToast) learningToast.style.display = "none";
    }, 3500);
  }
}

function escapeHtml(str) {
  if (!str) return "";
  return String(str)
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/"/g, "&quot;")
    .replace(/'/g, "&#039;");
}

async function loadModels() {
  if (isLoadingModels) return;
  isLoadingModels = true;

  try {
    if (refreshModelsBtn) {
      refreshModelsBtn.style.transform = "rotate(180deg)";
      setTimeout(() => {
        if (refreshModelsBtn) refreshModelsBtn.style.transform = "none";
      }, 300);
    }
    const settingsRefreshBtn = document.getElementById("settings-refresh-btn");
    if (settingsRefreshBtn) {
      settingsRefreshBtn.style.transform = "rotate(180deg)";
      setTimeout(() => {
        if (settingsRefreshBtn) settingsRefreshBtn.style.transform = "none";
      }, 300);
    }

    const models = await invokeTauri("get_models");
    if (models) {
      installedModels = models;
      renderModelSelector();
      renderSettingsView();
      const sidebarBadge = document.getElementById("sidebar-models-count");
      if (sidebarBadge) sidebarBadge.textContent = models.length;
    }
  } catch (err) {
    console.error("Failed to load models:", err);
  } finally {
    isLoadingModels = false;
  }
}

function renderModelSelector() {
  if (!modelSelect) return;
  hiddenModels = JSON.parse(localStorage.getItem("hermes_hidden_models") || "[]");

  // Filter models that are not hidden
  let visibleModels = installedModels.filter((m) => !hiddenModels.includes(m.name));

  // If all models are marked hidden, fallback to showing all so user is never locked out
  if (visibleModels.length === 0 && installedModels.length > 0) {
    visibleModels = installedModels;
  }

  // Ensure current active model is always in selector (with tag if hidden)
  const savedModel = localStorage.getItem("hermes_selected_model");
  if (savedModel && installedModels.some((m) => m.name === savedModel)) {
    currentActiveModel = savedModel;
  } else if (installedModels.length > 0) {
    currentActiveModel = installedModels[0].name;
    localStorage.setItem("hermes_selected_model", currentActiveModel);
  }

  if (currentActiveModel && !visibleModels.some((m) => m.name === currentActiveModel)) {
    const activeObj = installedModels.find((m) => m.name === currentActiveModel);
    if (activeObj) {
      visibleModels = [activeObj, ...visibleModels];
    }
  }

  modelSelect.innerHTML = "";
  if (visibleModels.length === 0 && currentActiveModel) {
    // Ollama is offline or empty: keep showing the saved choice rather than replacing it.
    visibleModels = [{ name: currentActiveModel, display_name: `${currentActiveModel.split("/").pop()} (offline)` }];
  }
  visibleModels.forEach((m) => {
    const opt = document.createElement("option");
    opt.value = m.name;
    const isHidden = hiddenModels.includes(m.name);
    opt.textContent = isHidden ? `${m.display_name} [Hidden]` : m.display_name;
    modelSelect.appendChild(opt);
  });

  if (visibleModels.some((m) => m.name === currentActiveModel)) {
    modelSelect.value = currentActiveModel;
  }

  updateModelDisplay();
  syncActiveModel();
}

let lastSyncedModel = null;
function syncActiveModel() {
  if (currentActiveModel && currentActiveModel !== lastSyncedModel) {
    lastSyncedModel = currentActiveModel;
    invokeTauri("set_active_model", { model: currentActiveModel }).catch(() => {});
  }
}

function updateModelDisplay() {
  const selectedText = modelSelect.options[modelSelect.selectedIndex]?.text || "Gemma 4 e4b";
  const shortName = selectedText.split(" (")[0].replace(" [Hidden]", "");
  if (terminalModelBadge) {
    terminalModelBadge.textContent = `Model: ${shortName}`;
  }
}

async function switchModelHandler(newModel) {
  if (!newModel) return;
  const oldModel = currentActiveModel;
  localStorage.setItem("hermes_selected_model", newModel);
  currentActiveModel = newModel;

  if (modelSelect && modelSelect.value !== newModel) {
    modelSelect.value = newModel;
  }

  renderModelSelector();
  updateModelDisplay();
  renderSettingsView();

  // Optimizing VRAM: Evict old model and pre-warm new model into RTX 5070 VRAM
  if (oldModel && oldModel !== newModel) {
    if (terminalModelBadge) {
      terminalModelBadge.textContent = "Swapping VRAM...";
    }
    try {
      await invokeTauri("switch_model", { oldModel, newModel });
    } catch (e) {
      console.warn("Model swap notice:", e);
    }
    updateModelDisplay();
    renderSettingsView();
    showToastNotification(`Active model switched to ${newModel}`);
    insertModelSwitchNotice(newModel);
  }
}

function insertModelSwitchNotice(newModel) {
  if (!chatContainer) return;
  const activeMsgs = isIncognito ? volatileIncognitoMessages : messages;
  if (!activeMsgs || activeMsgs.length === 0) return;

  const modelObj = installedModels.find((m) => m.name === newModel);
  const displayName = modelObj ? modelObj.display_name : newModel;

  const pill = document.createElement("div");
  pill.className = "chat-model-switch-pill";
  pill.innerHTML = `
    <span>Switched to <strong>${escapeHtml(displayName)}</strong></span>
    <button type="button" class="btn-resume-chat">Continue</button>
    <button type="button" class="btn-regen-with-model">Regenerate</button>
  `;
  pill.querySelector(".btn-resume-chat").addEventListener("click", () => {
    chatInput.focus();
  });
  pill.querySelector(".btn-regen-with-model").addEventListener("click", () => {
    regenerateLastTurn();
  });
  chatContainer.appendChild(pill);
  chatContainer.scrollTop = chatContainer.scrollHeight;
}

function displayChatModelPicker() {
  const modelObj = installedModels.find((m) => m.name === currentActiveModel);
  const currentDisplay = modelObj ? modelObj.display_name : currentActiveModel;

  const msgDiv = document.createElement("div");
  msgDiv.className = "message assistant";

  const senderDiv = document.createElement("div");
  senderDiv.className = "message-sender";
  senderDiv.textContent = "Toby Bot";
  msgDiv.appendChild(senderDiv);

  const contentDiv = document.createElement("div");
  contentDiv.className = "message-content";

  const header = document.createElement("div");
  header.style.marginBottom = "8px";
  header.innerHTML = `Using <strong>${escapeHtml(currentDisplay)}</strong>. Pick another:`;
  contentDiv.appendChild(header);

  const btnContainer = document.createElement("div");
  btnContainer.style.display = "flex";
  btnContainer.style.flexWrap = "wrap";
  btnContainer.style.gap = "6px";
  btnContainer.style.marginTop = "8px";

  installedModels.forEach((m) => {
    const isCur = m.name === currentActiveModel;
    const btn = document.createElement("button");
    btn.type = "button";
    btn.className = "model-action-btn";
    if (isCur) {
      btn.classList.add("btn-active-select");
      btn.textContent = `✓ ${m.display_name}`;
    } else {
      btn.textContent = m.display_name;
      btn.addEventListener("click", async () => {
        await switchModelHandler(m.name);
        msgDiv.remove();
      });
    }
    btnContainer.appendChild(btn);
  });

  contentDiv.appendChild(btnContainer);
  msgDiv.appendChild(contentDiv);
  chatContainer.appendChild(msgDiv);
  chatContainer.scrollTop = chatContainer.scrollHeight;
}

modelSelect.addEventListener("change", async () => {
  await switchModelHandler(modelSelect.value);
});

if (refreshModelsBtn) {
  refreshModelsBtn.addEventListener("click", () => {
    loadModels();
  });
}

async function renderSettingsView() {
  // 1. Fetch system & Ollama status
  try {
    const status = await invokeTauri("check_ollama_status");
    const ollamaDot = document.getElementById("stat-ollama-dot");
    const ollamaVal = document.getElementById("stat-ollama-val");
    if (ollamaDot && ollamaVal) {
      if (status && status.is_online) {
        ollamaDot.className = "stat-dot";
        ollamaVal.textContent = status.version ? `v${status.version} Online` : "Connected";
      } else {
        ollamaDot.className = "stat-dot offline";
        ollamaVal.textContent = "Offline (Port 11434)";
      }
    }
  } catch (e) {
    console.warn("Could not query Ollama status:", e);
  }

  hiddenModels = JSON.parse(localStorage.getItem("hermes_hidden_models") || "[]");

  // 2. Overview Stats
  const statModelsCount = document.getElementById("stat-models-count");
  const statStorageVal = document.getElementById("stat-storage-val");
  const statHiddenCount = document.getElementById("stat-hidden-count");
  const installedTabBadge = document.getElementById("installed-tab-badge");
  const filterCountAll = document.getElementById("filter-count-all");
  const filterCountVisible = document.getElementById("filter-count-visible");
  const filterCountHidden = document.getElementById("filter-count-hidden");

  const totalBytes = installedModels.reduce((acc, m) => acc + (m.size || 0), 0);
  const hiddenOnSystem = hiddenModels.filter((h) => installedModels.some((m) => m.name === h)).length;
  const visibleCount = installedModels.length - hiddenOnSystem;

  if (statModelsCount) statModelsCount.textContent = installedModels.length;
  if (statStorageVal) statStorageVal.textContent = formatBytes(totalBytes);
  if (statHiddenCount) statHiddenCount.textContent = hiddenOnSystem;
  if (installedTabBadge) installedTabBadge.textContent = installedModels.length;
  if (filterCountAll) filterCountAll.textContent = installedModels.length;
  if (filterCountVisible) filterCountVisible.textContent = visibleCount;
  if (filterCountHidden) filterCountHidden.textContent = hiddenOnSystem;

  // 3. Render Installed Models Grid
  renderInstalledGrid();

  // 4. Render Recommended Catalog Grid
  renderCatalogGrid();
}

function renderInstalledGrid() {
  const grid = document.getElementById("installed-models-grid");
  if (!grid) return;

  const query = installedSearchQuery.toLowerCase().trim();
  let filtered = installedModels.filter((m) => {
    const isHidden = hiddenModels.includes(m.name);
    if (currentInstalledFilter === "visible" && isHidden) return false;
    if (currentInstalledFilter === "hidden" && !isHidden) return false;

    if (query) {
      const matchName = m.name.toLowerCase().includes(query);
      const matchDisplay = m.display_name.toLowerCase().includes(query);
      const matchFam = (m.family || "").toLowerCase().includes(query);
      const matchQuant = (m.quantization || "").toLowerCase().includes(query);
      const matchParam = (m.parameter_size || "").toLowerCase().includes(query);
      return matchName || matchDisplay || matchFam || matchQuant || matchParam;
    }
    return true;
  });

  if (filtered.length === 0) {
    grid.innerHTML = `
      <div class="models-empty-state">
        <svg width="32" height="32" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><circle cx="12" cy="12" r="10"></circle><line x1="8" y1="12" x2="16" y2="12"></line></svg>
        <p>${query ? `Nothing matches "${escapeHtml(query)}"` : "Nothing here"}</p>
      </div>
    `;
    return;
  }

  grid.innerHTML = "";
  filtered.forEach((m) => {
    const isHidden = hiddenModels.includes(m.name);
    const isActive = m.name === currentActiveModel;

    const card = document.createElement("div");
    card.className = `model-card${isActive ? " active-model" : ""}${isHidden ? " hidden-model" : ""}`;

    const paramBadge = m.parameter_size ? `<span class="model-badge params">${m.parameter_size}</span>` : "";
    const quantBadge = m.quantization ? `<span class="model-badge quant">${m.quantization}</span>` : "";
    const familyBadge = m.family ? `<span class="model-badge family">${m.family}</span>` : "";
    const activeBadge = isActive ? `<span class="model-badge active-badge">Active</span>` : "";
    const hiddenBadge = isHidden ? `<span class="model-badge hidden-badge">Hidden</span>` : "";

    const sizeStr = formatBytes(m.size);

    card.innerHTML = `
      <div class="model-card-header">
        <div class="model-card-title-group">
          <div class="model-card-name">${escapeHtml(m.display_name)}</div>
          <div class="model-card-subname">${escapeHtml(m.name)}</div>
          <div class="model-badges-group">
            ${activeBadge}
            ${hiddenBadge}
            ${familyBadge}
            ${paramBadge}
            ${quantBadge}
            <span class="model-badge">${sizeStr}</span>
          </div>
        </div>
      </div>


      <div class="model-card-actions">
        <div>
          ${
            isActive
              ? `<span class="model-action-btn btn-active-select" style="cursor: default;"><svg width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.5"><polyline points="20 6 9 17 4 12"></polyline></svg> Active</span>`
              : `<button type="button" class="model-action-btn set-active-btn" data-model="${escapeHtml(m.name)}">Use</button>`
          }
        </div>

        <div>
          <button type="button" class="model-action-btn btn-toggle-vis toggle-vis-btn" data-model="${escapeHtml(m.name)}" title="${isHidden ? "Show in model picker" : "Hide from model picker"}">
            ${
              isHidden
                ? `<svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><path d="M1 12s4-8 11-8 11 8 11 8-4 8-11 8-11-8-11-8z"></path><circle cx="12" cy="12" r="3"></circle></svg> Show`
                : `<svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><path d="M17.94 17.94A10.07 10.07 0 0 1 12 20c-7 0-11-8-11-8a18.45 18.45 0 0 1 5.06-5.94M9.9 4.24A9.12 9.12 0 0 1 12 4c7 0 11 8 11 8a18.5 18.5 0 0 1-2.16 3.19m-6.72-1.07a3 3 0 1 1-4.24-4.24"></path><line x1="1" y1="1" x2="23" y2="23"></line></svg> Hide`
            }
          </button>

          <button type="button" class="model-action-btn btn-uninstall uninstall-btn" data-model="${escapeHtml(m.name)}" title="Uninstall">
            <svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><polyline points="3 6 5 6 21 6"></polyline><path d="M19 6v14a2 2 0 0 1-2 2H7a2 2 0 0 1-2-2V6m3 0V4a2 2 0 0 1 2-2h4a2 2 0 0 1 2 2v2"></path></svg>
          </button>
        </div>
      </div>
    `;

    grid.appendChild(card);
  });

  // Attach button events
  grid.querySelectorAll(".set-active-btn").forEach((btn) => {
    btn.addEventListener("click", () => {
      switchModelHandler(btn.dataset.model);
    });
  });

  grid.querySelectorAll(".toggle-vis-btn").forEach((btn) => {
    btn.addEventListener("click", () => {
      toggleModelVisibility(btn.dataset.model);
    });
  });

  grid.querySelectorAll(".uninstall-btn").forEach((btn) => {
    btn.addEventListener("click", () => {
      const modelObj = installedModels.find((m) => m.name === btn.dataset.model);
      if (modelObj) {
        openUninstallModal(modelObj);
      }
    });
  });
}

function renderCatalogGrid() {
  const grid = document.getElementById("catalog-models-grid");
  if (!grid) return;

  grid.innerHTML = "";
  RECOMMENDED_CATALOG.forEach((item) => {
    const isInstalled = installedModels.some(
      (m) => m.name === item.tag || m.name.toLowerCase() === item.tag.toLowerCase()
    );
    const isInstalling = activePullModel === item.tag;

    const card = document.createElement("div");
    card.className = "catalog-card";

    card.innerHTML = `
      <div class="catalog-card-header">
        <div class="catalog-card-title-group">
          <h4>${escapeHtml(item.title)}</h4>
          <span class="catalog-model-tag">${escapeHtml(item.tag)}</span>
        </div>
        <span class="preset-badge ${item.roleClass}">${escapeHtml(item.role)}</span>
      </div>

      <p class="catalog-card-desc">${escapeHtml(item.desc)}</p>


      <div class="catalog-card-actions">
        ${
          isInstalling
            ? `<button type="button" class="btn-catalog-install" disabled>Installing…</button>`
            : isInstalled
            ? `<div style="display: flex; gap: 8px;">
                <span class="btn-catalog-installed">
                  <svg width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.5"><polyline points="20 6 9 17 4 12"></polyline></svg> Installed
                </span>
                <button type="button" class="btn-catalog-install" data-tag="${escapeHtml(item.tag)}" data-action="manage">Manage</button>
              </div>`
            : `<button type="button" class="btn-catalog-install" data-tag="${escapeHtml(item.tag)}" data-action="install">
                <svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><path d="M21 15v4a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-4"></path><polyline points="7 10 12 15 17 10"></polyline><line x1="12" y1="15" x2="12" y2="3"></line></svg>
                Install (${item.size})
              </button>`
        }
      </div>
    `;

    grid.appendChild(card);
  });

  grid.querySelectorAll(".btn-catalog-install").forEach((btn) => {
    btn.addEventListener("click", () => {
      const tag = btn.dataset.tag;
      const action = btn.dataset.action;
      if (action === "manage") {
        const installedSubtab = document.getElementById("subtab-installed-btn");
        if (installedSubtab) installedSubtab.click();
        const searchInput = document.getElementById("installed-search-input");
        if (searchInput) {
          searchInput.value = tag.split("/").pop();
          installedSearchQuery = searchInput.value;
          renderInstalledGrid();
        }
      } else if (action === "install") {
        startModelInstall(tag);
      }
    });
  });
}

function toggleModelVisibility(modelName) {
  hiddenModels = JSON.parse(localStorage.getItem("hermes_hidden_models") || "[]");
  const idx = hiddenModels.indexOf(modelName);
  const nowHidden = idx === -1;
  if (nowHidden) {
    hiddenModels.push(modelName);
  } else {
    hiddenModels.splice(idx, 1);
  }
  localStorage.setItem("hermes_hidden_models", JSON.stringify(hiddenModels));
  renderModelSelector();
  renderSettingsView();
  showToastNotification(`Model '${modelName}' is now ${nowHidden ? "hidden from" : "visible in"} the workspace selector`);
}

function openUninstallModal(model) {
  uninstallTargetModel = model;
  const modal = document.getElementById("uninstall-modal");
  const targetName = document.getElementById("uninstall-target-name");
  const detailsCard = document.getElementById("uninstall-details-card");
  const statusMsg = document.getElementById("uninstall-status-msg");
  const confirmBtn = document.getElementById("uninstall-confirm-btn");
  const btnLabel = document.getElementById("uninstall-btn-label");

  if (!modal || !targetName || !detailsCard) return;

  targetName.textContent = model.display_name || model.name;
  statusMsg.textContent = "";
  if (confirmBtn) confirmBtn.disabled = false;
  if (btnLabel) btnLabel.textContent = "Uninstall";

  const sizeStr = formatBytes(model.size);
  detailsCard.innerHTML = `
    <div class="detail-row"><span class="detail-key">Tag</span> <span class="detail-val">${escapeHtml(model.name)}</span></div>
    <div class="detail-row"><span class="detail-key">Frees</span> <span class="detail-val">${sizeStr}</span></div>
  `;

  modal.style.display = "flex";
}

function closeUninstallModal() {
  const modal = document.getElementById("uninstall-modal");
  if (modal) modal.style.display = "none";
  uninstallTargetModel = null;
}

async function confirmUninstall() {
  if (!uninstallTargetModel) return;
  const confirmBtn = document.getElementById("uninstall-confirm-btn");
  const btnLabel = document.getElementById("uninstall-btn-label");
  const statusMsg = document.getElementById("uninstall-status-msg");

  const targetName = uninstallTargetModel.name;
  const displayTitle = uninstallTargetModel.display_name || targetName;

  try {
    if (confirmBtn) confirmBtn.disabled = true;
    if (btnLabel) btnLabel.textContent = "Uninstalling…";
    if (statusMsg) statusMsg.textContent = "";

    await invokeTauri("uninstall_model", { model: targetName });

    // Clean up hidden models list
    hiddenModels = hiddenModels.filter((h) => h !== targetName);
    localStorage.setItem("hermes_hidden_models", JSON.stringify(hiddenModels));

    // If uninstalled model was active, switch to next available
    if (currentActiveModel === targetName) {
      const remaining = installedModels.filter((m) => m.name !== targetName);
      if (remaining.length > 0) {
        currentActiveModel = remaining[0].name;
        localStorage.setItem("hermes_selected_model", currentActiveModel);
      } else {
        currentActiveModel = "";
      }
    }

    closeUninstallModal();
    showToastNotification(`Model '${displayTitle}' uninstalled successfully`);
    await loadModels();
  } catch (err) {
    if (statusMsg) statusMsg.textContent = `Error: ${err}`;
    if (confirmBtn) confirmBtn.disabled = false;
    if (btnLabel) btnLabel.textContent = "Try Again";
  }
}

async function startModelInstall(modelName) {
  const cleanName = modelName.trim();
  if (!cleanName) return;

  if (activePullModel) {
    alert(`An installation for '${activePullModel}' is currently running. Please wait or cancel it first.`);
    return;
  }

  activePullModel = cleanName;
  const activeCard = document.getElementById("active-install-card");
  const modelNameEl = document.getElementById("install-model-name");
  const statusText = document.getElementById("install-status-text");
  const progressBar = document.getElementById("install-progress-bar");
  const bytesText = document.getElementById("install-bytes-text");
  const percentText = document.getElementById("install-percent-text");

  if (activeCard) {
    activeCard.style.display = "flex";
    if (modelNameEl) modelNameEl.textContent = cleanName;
    if (statusText) statusText.textContent = "Connecting to Ollama & registry...";
    if (progressBar) progressBar.style.width = "0%";
    if (bytesText) bytesText.textContent = "0 MB / 0 MB";
    if (percentText) percentText.textContent = "0%";
  }

  renderSettingsView();

  try {
    await invokeTauri("install_model", { model: cleanName });
    showToastNotification(`Model '${cleanName}' installed successfully!`);
    await loadModels();
    await switchModelHandler(cleanName);
  } catch (err) {
    if (!String(err).toLowerCase().includes("cancel")) {
      alert(`Model installation failed: ${err}`);
    }
  } finally {
    activePullModel = null;
    if (activeCard) activeCard.style.display = "none";
    renderSettingsView();
  }
}

async function cancelInstall() {
  try {
    await invokeTauri("cancel_install_model");
    activePullModel = null;
    const activeCard = document.getElementById("active-install-card");
    if (activeCard) activeCard.style.display = "none";
    renderSettingsView();
    showToastNotification("Model installation cancelled");
  } catch (e) {
    console.warn("Cancel notice:", e);
  }
}

function initSettingsEventListeners() {
  // Settings Button in header
  const openSettingsBtn = document.getElementById("open-settings-btn");
  if (openSettingsBtn) {
    openSettingsBtn.addEventListener("click", () => {
      const settingsTab = document.getElementById("tab-settings");
      if (settingsTab) settingsTab.click();
    });
  }

  // Refresh in settings header
  const settingsRefreshBtn = document.getElementById("settings-refresh-btn");
  if (settingsRefreshBtn) {
    settingsRefreshBtn.addEventListener("click", () => {
      loadModels();
    });
  }

  // Sub-tabs navigation
  const subtabs = document.querySelectorAll("#settings-subtabs .settings-subtab");
  subtabs.forEach((tab) => {
    tab.addEventListener("click", () => {
      const sub = tab.dataset.subtab;
      subtabs.forEach((t) => t.classList.remove("active"));
      tab.classList.add("active");

      const panes = document.querySelectorAll(".settings-pane");
      panes.forEach((p) => (p.style.display = "none"));

      if (sub === "installed") {
        const pane = document.getElementById("pane-installed-models");
        if (pane) pane.style.display = "flex";
      } else if (sub === "install-new") {
        const pane = document.getElementById("pane-install-new");
        if (pane) pane.style.display = "flex";
      } else if (sub === "presets") {
        const pane = document.getElementById("pane-presets");
        if (pane) pane.style.display = "flex";
      } else if (sub === "cron") {
        const pane = document.getElementById("pane-cron");
        if (pane) pane.style.display = "flex";
        renderCronView();
      } else if (sub === "intake") {
        const pane = document.getElementById("pane-intake");
        if (pane) pane.style.display = "flex";
      }
    });
  });

  // Search input in installed tab
  const searchInput = document.getElementById("installed-search-input");
  if (searchInput) {
    searchInput.addEventListener("input", (e) => {
      installedSearchQuery = e.target.value;
      renderInstalledGrid();
    });
  }

  // Filter pills in installed tab
  const filterPills = document.querySelectorAll(".filter-pill");
  filterPills.forEach((pill) => {
    pill.addEventListener("click", () => {
      filterPills.forEach((p) => p.classList.remove("active"));
      pill.classList.add("active");
      currentInstalledFilter = pill.dataset.filter || "all";
      renderInstalledGrid();
    });
  });

  // Custom pull form
  const customPullForm = document.getElementById("custom-pull-form");
  const customModelInput = document.getElementById("custom-model-input");
  if (customPullForm && customModelInput) {
    customPullForm.addEventListener("submit", (e) => {
      e.preventDefault();
      const val = customModelInput.value.trim();
      if (val) {
        startModelInstall(val);
        customModelInput.value = "";
      }
    });
  }

  // Cancel install button
  const cancelInstallBtn = document.getElementById("cancel-install-btn");
  if (cancelInstallBtn) {
    cancelInstallBtn.addEventListener("click", () => {
      cancelInstall();
    });
  }

  // Uninstall modal buttons
  const uninstallModalCloseBtn = document.getElementById("uninstall-modal-close-btn");
  const uninstallCancelBtn = document.getElementById("uninstall-cancel-btn");
  const uninstallConfirmBtn = document.getElementById("uninstall-confirm-btn");
  const uninstallModal = document.getElementById("uninstall-modal");

  if (uninstallModalCloseBtn) uninstallModalCloseBtn.addEventListener("click", closeUninstallModal);
  if (uninstallCancelBtn) uninstallCancelBtn.addEventListener("click", closeUninstallModal);
  if (uninstallConfirmBtn) uninstallConfirmBtn.addEventListener("click", confirmUninstall);

  if (uninstallModal) {
    uninstallModal.addEventListener("click", (e) => {
      if (e.target === uninstallModal) closeUninstallModal();
    });
  }

  // Listen to model install progress event from backend
  if (window.__TAURI__ && window.__TAURI__.event) {
    window.__TAURI__.event.listen("model-install-progress", (e) => {
      const data = e.payload;
      if (!data) return;

      const activeCard = document.getElementById("active-install-card");
      const modelNameEl = document.getElementById("install-model-name");
      const statusText = document.getElementById("install-status-text");
      const progressBar = document.getElementById("install-progress-bar");
      const bytesText = document.getElementById("install-bytes-text");
      const percentText = document.getElementById("install-percent-text");

      if (!activeCard) return;

      if (data.model && modelNameEl) modelNameEl.textContent = data.model;

      if (data.done) {
        if (data.error) {
          if (statusText) statusText.textContent = `Error: ${data.error}`;
        } else {
          if (statusText) statusText.textContent = "Installation complete!";
          if (progressBar) progressBar.style.width = "100%";
          if (percentText) percentText.textContent = "100%";
        }
      } else {
        if (data.status && statusText) statusText.textContent = data.status;
        if (data.percent !== undefined && data.percent !== null && progressBar && percentText) {
          progressBar.style.width = `${Math.min(100, Math.max(0, data.percent))}%`;
          percentText.textContent = `${data.percent.toFixed(1)}%`;
        }
        if (data.completed !== undefined && data.total !== undefined && data.total > 0 && bytesText) {
          const compMB = (data.completed / (1024 * 1024)).toFixed(1);
          const totMB = (data.total / (1024 * 1024)).toFixed(1);
          bytesText.textContent = `${compMB} MB / ${totMB} MB`;
        }
      }
    });
  }
}

// -------------------------------------------------------------
// 2. TTS Voice Selection & Audio Playback
// -------------------------------------------------------------
async function loadVoices() {
  try {
    const voices = await invokeTauri("get_voices");
    if (voices && voices.length > 0) {
      voiceSelect.innerHTML = "";
      voices.forEach((v) => {
        const opt = document.createElement("option");
        opt.value = v.id;
        opt.textContent = `${v.name}`;
        voiceSelect.appendChild(opt);
      });

      const savedVoice = localStorage.getItem("hermes_preferred_voice");
      if (savedVoice && voices.some((v) => v.id === savedVoice)) {
        voiceSelect.value = savedVoice;
      }
    }
  } catch (err) {
    console.error("Failed to load voices:", err);
  }
}

voiceSelect.addEventListener("change", () => {
  localStorage.setItem("hermes_preferred_voice", voiceSelect.value);
});

// Auto-speak preference
const savedAutoSpeak = localStorage.getItem("hermes_auto_speak");
if (savedAutoSpeak !== null) {
  autoSpeakToggle.checked = savedAutoSpeak === "true";
}
autoSpeakToggle.addEventListener("change", () => {
  localStorage.setItem("hermes_auto_speak", autoSpeakToggle.checked);
});

// Stop Speech button
stopSpeechBtn.addEventListener("click", async () => {
  await invokeTauri("stop_speaking");
  stopSpeechBtn.style.display = "none";
  isSpeaking = false;
});

async function speak(text) {
  if (!text) return;
  const voice = voiceSelect.value || "af_heart";
  try {
    stopSpeechBtn.style.display = "inline-flex";
    isSpeaking = true;
    // Resolves when playback finishes or is stopped.
    await invokeTauri("speak_text", { text, voice });
  } catch (err) {
    console.error("TTS playback error:", err);
  } finally {
    stopSpeechBtn.style.display = "none";
    isSpeaking = false;
  }
}

// -------------------------------------------------------------
// 3. Navigation Workspaces & View Manager
// -------------------------------------------------------------
const VIEW_SECTION = { sessions: "chat", terminal: "code", split: "code", intake: "dispatch", models: "settings" };
const SECTION_TITLES = { chat: "Chat", code: "Code", tasks: "Tasks", dispatch: "Agents", cron: "Schedules", context: "Memory", settings: "Settings" };
let currentView = "chat";
// The editor needs the width, so the sidebar shrinks to icons there unless reopened.
let sidebarOpenInEditor = false;

function applySidebarState() {
  const saved = localStorage.getItem("hermes_sidebar_collapsed") === "true";
  const collapsed = currentView === "code" ? !sidebarOpenInEditor : saved;
  document.getElementById("app-sidebar")?.classList.toggle("collapsed", collapsed);
}

function switchView(view) {
  if (!view) view = "chat";
  
  // Normalize aliases
  if (view === "discord" || view === "prefs") view = "settings";
  if (view === "agents" || view === "subagent" || view === "subagents") view = "dispatch";

  // Some views are sub-tabs of a sidebar entry.
  const section = VIEW_SECTION[view] || view;
  document.querySelectorAll(".nav-tab").forEach((tab) => {
    tab.classList.toggle("active", tab.dataset.view === section);
  });
  document.querySelectorAll("#view-subnav .segmented").forEach((group) => {
    group.hidden = group.dataset.group !== section;
  });
  document.querySelectorAll("#view-subnav [data-view]").forEach((btn) => {
    btn.classList.toggle("active", btn.dataset.view === view);
  });
  const subnav = document.getElementById("view-subnav");
  if (subnav) subnav.hidden = !subnav.querySelector(".segmented:not([hidden])");
  currentView = view;
  applySidebarState();

  const titleEl = document.getElementById("current-view-title");
  if (titleEl && SECTION_TITLES[section]) {
    titleEl.textContent = SECTION_TITLES[section];
  }

  // Clear any conflicting inline styles on panel sections
  const allPanels = document.querySelectorAll(".panel-section");
  allPanels.forEach((p) => {
    p.style.display = "";
  });

  if (workspaceViews) {
    workspaceViews.className = `workspace-views view-mode-${view}`;
  }
  localStorage.setItem("hermes_preferred_view", view);

  if (view === "terminal" || view === "split") {
    setTimeout(fitTerminal, 60);
    setTimeout(fitTerminal, 250);
  } else if (view === "code") {
    window.hermesIde?.show();
  } else if (view === "cron") {
    renderCronView();
  } else if (view === "dispatch") {
    renderDispatchView();
    renderDispatchJobs();
  } else if (view === "tasks") {
    renderTasksView();
  } else if (view === "settings") {
    renderPrefsView();
  } else if (view === "context") {
    renderContextView();
  } else if (view === "models") {
    renderSettingsView();
  } else if (view === "sessions") {
    renderSessionsView();
  } else if (view === "chat") {
    window.tobyHome?.render();
  }
}

function syncZeroBadges() {
  document.querySelectorAll(".tab-badge").forEach((badge) => {
    const update = () => badge.classList.toggle("is-zero", badge.textContent.trim() === "0");
    update();
    new MutationObserver(update).observe(badge, { childList: true, characterData: true, subtree: true });
  });
}

function setupNavigation() {
  syncZeroBadges();
  const tabs = document.querySelectorAll(".nav-tab");
  tabs.forEach((tab) => {
    tab.addEventListener("click", () => {
      const view = tab.dataset.view;
      if (view) switchView(view);
    });
  });

  document.querySelectorAll("#view-subnav [data-view]").forEach((btn) => {
    btn.addEventListener("click", () => switchView(btn.dataset.view));
  });

  // Sidebar toggle button (collapsible activity rail)
  const sidebar = document.getElementById("app-sidebar");
  const sidebarToggleBtn = document.getElementById("sidebar-toggle-btn");
  if (sidebar && sidebarToggleBtn) {
    sidebarToggleBtn.addEventListener("click", () => {
      if (currentView === "code") {
        sidebarOpenInEditor = !sidebarOpenInEditor;
      } else {
        const collapsed = !sidebar.classList.contains("collapsed");
        localStorage.setItem("hermes_sidebar_collapsed", collapsed);
      }
      applySidebarState();
      setTimeout(fitTerminal, 200);
    });
  }

  // Restore preferred view or default to chat
  const savedView = localStorage.getItem("hermes_preferred_view") || "chat";
  switchView(savedView);
}

// -------------------------------------------------------------
// 4. Integrated Terminal (PTY + xterm.js)
// -------------------------------------------------------------
async function initTerminal() {
  const container = document.getElementById("terminal-mount");
  if (!container || !window.Terminal) {
    console.warn("xterm not loaded or terminal container missing");
    return;
  }

  term = new window.Terminal({
    cursorBlink: true,
    cursorStyle: "block",
    scrollback: 2500,
    fontFamily: 'ui-monospace, SFMono-Regular, "Cascadia Code", "Fira Code", monospace',
    fontSize: 13,
    lineHeight: 1.25,
    theme: {
      background: "#0e0f11",
      foreground: "#ececee",
      cursor: "#4fd1b0",
      cursorAccent: "#0e0f11",
      selectionBackground: "#4fd1b047",
      black: "#17181b",
      red: "#ff7b72",
      green: "#3fb950",
      yellow: "#d29922",
      blue: "#58a6ff",
      magenta: "#bc8cff",
      cyan: "#39c5cf",
      white: "#d0d7de",
      brightBlack: "#484f58",
      brightRed: "#ffa198",
      brightGreen: "#56d364",
      brightYellow: "#e3b341",
      brightBlue: "#79c0ff",
      brightMagenta: "#d2a8ff",
      brightCyan: "#56d4dd",
      brightWhite: "#ffffff",
    },
    convertEol: true,
  });

  if (window.FitAddon && window.FitAddon.FitAddon) {
    fitAddon = new window.FitAddon.FitAddon();
    term.loadAddon(fitAddon);
  }

  term.open(container);

  // Send keystrokes from xterm to Rust PTY
  term.onData((data) => {
    invokeTauri("terminal_write", { data }).catch((err) => {
      console.error("Failed to write to terminal:", err);
    });
  });

  // Buffered terminal data rendering with requestAnimationFrame
  let termBuffer = "";
  let termRafId = null;

  function flushTermBuffer() {
    if (term && termBuffer.length > 0) {
      term.write(termBuffer);
      termBuffer = "";
    }
    termRafId = null;
  }

  // Listen to PTY output from Rust backend
  if (window.__TAURI__ && window.__TAURI__.event) {
    window.__TAURI__.event.listen("terminal-data", (event) => {
      if (term && event.payload) {
        termBuffer += event.payload;
        if (!termRafId) {
          termRafId = requestAnimationFrame(flushTermBuffer);
        }
      }
    });

    window.__TAURI__.event.listen("terminal-exit", () => {
      if (term) {
        if (termBuffer.length > 0) flushTermBuffer();
        term.writeln("\r\n\x1b[33m[Session terminated. Click 'Restart Shell' to open a new session]\x1b[0m");
      }
    });
  }

  // Initial fit & start backend PTY
  setTimeout(async () => {
    fitTerminal();
    try {
      await invokeTauri("terminal_start", {
        cols: term.cols || 80,
        rows: term.rows || 24,
      });
      fitTerminal();
    } catch (err) {
      console.error("Failed to start backend terminal:", err);
      term.writeln(`\r\n\x1b[31mFailed to start terminal: ${err}\x1b[0m`);
    }
  }, 100);

  // Debounced resize to eliminate IPC flooding and prevent UI sluggishness
  window.addEventListener("resize", debouncedFitTerminal);

  // Quick Action Buttons
  document.querySelectorAll(".quick-cmd-btn").forEach((btn) => {
    btn.addEventListener("click", async () => {
      const cmd = btn.dataset.cmd;
      if (cmd) {
        await invokeTauri("terminal_write", { data: cmd });
        if (term) term.focus();
      }
    });
  });

  if (termClearBtn) {
    termClearBtn.addEventListener("click", () => {
      if (term) {
        term.clear();
        term.focus();
      }
    });
  }

  if (termRestartBtn) {
    termRestartBtn.addEventListener("click", async () => {
      if (term) {
        term.reset();
        term.writeln("\x1b[36mRestarting shell session...\x1b[0m");
        try {
          await invokeTauri("terminal_restart", {
            cols: term.cols || 80,
            rows: term.rows || 24,
          });
          fitTerminal();
          term.focus();
        } catch (err) {
          term.writeln(`\x1b[31mRestart failed: ${err}\x1b[0m`);
        }
      }
    });
  }
}

let lastCols = 0;
let lastRows = 0;
let resizeDebounceTimer = null;

function debouncedFitTerminal() {
  clearTimeout(resizeDebounceTimer);
  resizeDebounceTimer = setTimeout(() => {
    fitTerminal();
  }, 120);
}

function fitTerminal() {
  if (fitAddon && term) {
    try {
      fitAddon.fit();
      if (term.cols !== lastCols || term.rows !== lastRows) {
        lastCols = term.cols;
        lastRows = term.rows;
        invokeTauri("terminal_resize", {
          cols: term.cols,
          rows: term.rows,
        }).catch(() => {});
      }
    } catch (e) {
      // Ignore fit errors if element is currently hidden
    }
  }
}

// -------------------------------------------------------------
// 5. Chat & AI Query
// -------------------------------------------------------------
function renderFormattedContent(container, rawText, plain = false) {
  container.innerHTML = "";
  if (!rawText) return;

  const parts = rawText.split(/(```[\s\S]*?```)/g);

  for (const part of parts) {
    if (!part) continue;

    if (part.startsWith("```") && part.endsWith("```")) {
      const firstNewline = part.indexOf("\n");
      let lang = "code";
      let code = "";

      if (firstNewline !== -1) {
        lang = part.slice(3, firstNewline).trim() || "code";
        code = part.slice(firstNewline + 1, -3);
      } else {
        code = part.slice(3, -3);
      }

      if (code.endsWith("\n")) {
        code = code.slice(0, -1);
      }

      const wrapper = document.createElement("div");
      wrapper.className = "code-block-wrapper";

      const header = document.createElement("div");
      header.className = "code-block-header";

      const langSpan = document.createElement("span");
      langSpan.className = "code-block-lang";
      langSpan.textContent = lang;

      const copyBtn = document.createElement("button");
      copyBtn.type = "button";
      copyBtn.className = "code-copy-btn";
      copyBtn.innerHTML = `<span>Copy</span>`;

      copyBtn.addEventListener("click", async () => {
        try {
          await navigator.clipboard.writeText(code);
          copyBtn.classList.add("copied");
          copyBtn.innerHTML = `<span>Copied!</span>`;
          setTimeout(() => {
            copyBtn.classList.remove("copied");
            copyBtn.innerHTML = `<span>Copy</span>`;
          }, 2000);
        } catch (e) {
          console.error("Clipboard copy failed:", e);
        }
      });

      header.appendChild(langSpan);

      const isShell = ["bash", "sh", "shell", "zsh", "terminal"].includes(lang.toLowerCase());
      if (isShell) {
        const runBtn = document.createElement("button");
        runBtn.type = "button";
        runBtn.className = "code-copy-btn code-run-btn";
        runBtn.innerHTML = `<span>Run</span>`;
        runBtn.title = "Run in terminal";
        runBtn.addEventListener("click", async () => {
          try {
            await invokeTauri("terminal_write", { data: code.trim() + "\n" });
            runBtn.classList.add("copied");
            runBtn.innerHTML = `<span>Executed</span>`;
            setTimeout(() => {
              runBtn.classList.remove("copied");
              runBtn.innerHTML = `<span>Run</span>`;
            }, 2000);
            if (workspaceViews.classList.contains("view-mode-chat")) {
              switchView("split");
            }
          } catch (e) {
            console.error("Terminal execution failed:", e);
          }
        });
        header.appendChild(runBtn);
      }

      header.appendChild(copyBtn);

      const pre = document.createElement("pre");
      pre.className = "code-block-pre";
      const codeEl = document.createElement("code");
      codeEl.textContent = code;
      pre.appendChild(codeEl);

      wrapper.appendChild(header);
      wrapper.appendChild(pre);
      container.appendChild(wrapper);
    } else if (plain) {
      const textSpan = document.createElement("div");
      textSpan.style.whiteSpace = "pre-wrap";
      textSpan.textContent = part;
      container.appendChild(textSpan);
    } else {
      container.appendChild(window.renderMarkdown(part, (url) => {
        invokeTauri("open_web_link", { url }).catch((e) => showToastNotification(String(e)));
      }));
    }
  }
}

// The chat turn in flight: { id, done } where `done` settles when its reply is in place.
let activeTurn = null;

async function stopResponse() {
  if (!isGeneratingAi || !activeTurn) return;
  try {
    await invokeTauri("stop_response", { turnId: activeTurn.id });
    showToastNotification("Response stopped");
  } catch (e) {
    console.warn("Could not stop response:", e);
  }
}

// Stops the running reply and waits until it has been recorded, so callers that reset or
// replace the conversation don't have a late reply land in the wrong chat.
async function stopAndWait() {
  const turn = activeTurn;
  if (!turn) return;
  await stopResponse();
  await turn.done.catch(() => {});
}

if (stopResponseBtn) {
  stopResponseBtn.addEventListener("click", stopResponse);
}

function anyOverlayOpen() {
  return ["cmd-palette-modal", "context-modal", "sessions-modal", "uninstall-modal"].some(
    (id) => document.getElementById(id)?.style.display === "flex"
  );
}

window.addEventListener("keydown", (e) => {
  // Esc also closes dialogs, cancels prompt edits and is used inside the terminal (vim, less):
  // only treat it as "stop" when it isn't doing one of those.
  if (e.key !== "Escape" || !isGeneratingAi || anyOverlayOpen()) return;
  if (e.target instanceof Element && e.target.closest(".xterm, .prompt-editor-container, .monaco-editor, .task-title, #cmd-palette-modal")) return;
  e.preventDefault();
  stopResponse();
});

function appendMessage(role, text, isGenerating = false, extras = {}) {
  const msgDiv = document.createElement("div");
  // "local" bubbles (slash command replies) are on screen only, not in the history.
  msgDiv.className = `message ${role}${isGenerating ? " generating" : ""}${extras.local ? " local" : ""}`;

  const senderDiv = document.createElement("div");
  senderDiv.className = "message-sender";
  senderDiv.textContent = role === "user" ? "You" : "Toby Bot";

  if (isIncognito) {
    const badge = document.createElement("span");
    badge.className = "incognito-bubble-badge";
    badge.textContent = "RAM Only";
    senderDiv.appendChild(badge);
  }

  msgDiv.appendChild(senderDiv);

  if (isGenerating) {
    const vizDiv = document.createElement("div");
    vizDiv.className = "generation-visualizer";
    vizDiv.innerHTML = `
      <div class="gen-head">
        <span class="generation-orb"><span class="orb-pulse"></span><span class="orb-core"></span></span>
        <span class="gen-label">Thinking</span>
        <span class="gen-metric-pill token-pill"></span>
        <button type="button" class="inline-stop-btn" title="Stop (Esc)">Stop</button>
      </div>
      <canvas class="generation-canvas"></canvas>
    `;

    const inlineStopBtn = vizDiv.querySelector(".inline-stop-btn");
    if (inlineStopBtn) {
      inlineStopBtn.addEventListener("click", stopResponse);
    }

    msgDiv.appendChild(vizDiv);

    const contentDiv = document.createElement("div");
    contentDiv.className = "message-content";
    contentDiv.innerHTML = '<span class="stream-text"></span><span class="stream-cursor"></span>';
    msgDiv.appendChild(contentDiv);
  } else {
    msgDiv.dataset.rawText = text;
    if (extras.images && extras.images.length) {
      msgDiv.appendChild(renderImageThumbs(extras.images));
    }
    if (extras.attachments && extras.attachments.length) {
      msgDiv.appendChild(renderAttachmentChips(extras.attachments));
    }
    if (extras.tools && extras.tools.length) {
      msgDiv.appendChild(renderToolSummary(extras.tools));
    }
    const contentDiv = document.createElement("div");
    contentDiv.className = "message-content";
    renderFormattedContent(contentDiv, text, role === "user");
    msgDiv.appendChild(contentDiv);

    if (role === "user" && !extras.local) {
      const actionsDiv = document.createElement("div");
      actionsDiv.className = "message-actions user-message-actions";

      const editBtn = document.createElement("button");
      editBtn.type = "button";
      editBtn.className = "edit-prompt-btn";
      editBtn.title = "Edit this prompt and re-run";
      editBtn.innerHTML = '<svg width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><path d="M11 4H4a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h14a2 2 0 0 0 2-2v-7"></path><path d="M18.5 2.5a2.121 2.121 0 0 1 3 3L12 15l-4 1 1-4 9.5-9.5z"></path></svg> Edit';
      editBtn.addEventListener("click", () => {
        startEditingUserPrompt(msgDiv);
      });

      actionsDiv.appendChild(editBtn);
      msgDiv.appendChild(actionsDiv);
    } else if (role === "assistant" && !extras.local) {
      const actionsDiv = document.createElement("div");
      actionsDiv.className = "message-actions";

      const listenBtn = document.createElement("button");
      listenBtn.type = "button";
      listenBtn.className = "speak-msg-btn";
      listenBtn.innerHTML = '<svg width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><polygon points="11 5 6 9 2 9 2 15 6 15 11 19 11 5"></polygon><path d="M19.07 4.93a10 10 0 0 1 0 14.14M15.54 8.46a5 5 0 0 1 0 7.07"></path></svg> Listen';
      listenBtn.title = "Play this message with current voice";
      listenBtn.addEventListener("click", () => {
        speak(text);
      });
      actionsDiv.appendChild(listenBtn);

      const regenBtn = document.createElement("button");
      regenBtn.type = "button";
      regenBtn.className = "regenerate-msg-btn";
      regenBtn.title = "Regenerate this response with active model";
      regenBtn.innerHTML = '<svg width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><polyline points="23 4 23 10 17 10"></polyline><polyline points="1 20 1 14 7 14"></polyline><path d="M3.51 9a9 9 0 0 1 14.85-3.36L23 10M1 14l4.64 4.36A9 9 0 0 0 20.49 15"></path></svg> Regenerate';
      regenBtn.addEventListener("click", () => {
        regenerateSpecificAssistantTurn(msgDiv);
      });
      actionsDiv.appendChild(regenBtn);

      msgDiv.appendChild(actionsDiv);
    }
  }

  chatContainer.appendChild(msgDiv);
  chatContainer.scrollTop = chatContainer.scrollHeight;
  return msgDiv;
}

function startEditingUserPrompt(msgDiv) {
  if (msgDiv.querySelector(".prompt-editor-container")) return;
  const contentEl = msgDiv.querySelector(".message-content");
  const actionsEl = msgDiv.querySelector(".user-message-actions");
  const currentText = msgDiv.dataset.rawText || contentEl.textContent || "";

  contentEl.style.display = "none";
  if (actionsEl) actionsEl.style.display = "none";

  const editorWrap = document.createElement("div");
  editorWrap.className = "prompt-editor-container";

  const textarea = document.createElement("textarea");
  textarea.className = "prompt-editor-textarea";
  textarea.value = currentText;
  textarea.rows = Math.min(8, Math.max(2, currentText.split("\n").length));

  const actionsWrap = document.createElement("div");
  actionsWrap.className = "prompt-editor-actions";

  const cancelBtn = document.createElement("button");
  cancelBtn.type = "button";
  cancelBtn.className = "btn-cancel-edit";
  cancelBtn.textContent = "Cancel";

  const saveBtn = document.createElement("button");
  saveBtn.type = "button";
  saveBtn.className = "btn-save-rerun";
  saveBtn.innerHTML = '<svg width="11" height="11" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.5"><polyline points="23 4 23 10 17 10"></polyline><polyline points="1 20 1 14 7 14"></polyline><path d="M3.51 9a9 9 0 0 1 14.85-3.36L23 10M1 14l4.64 4.36A9 9 0 0 0 20.49 15"></path></svg> Save & Re-run';

  actionsWrap.appendChild(cancelBtn);
  actionsWrap.appendChild(saveBtn);
  editorWrap.appendChild(textarea);
  editorWrap.appendChild(actionsWrap);
  msgDiv.appendChild(editorWrap);

  textarea.focus();
  textarea.setSelectionRange(textarea.value.length, textarea.value.length);

  function cancel() {
    editorWrap.remove();
    contentEl.style.display = "";
    if (actionsEl) actionsEl.style.display = "";
  }

  cancelBtn.addEventListener("click", cancel);

  async function submit() {
    const newText = textarea.value.trim();
    if (!newText) return;
    await stopAndWait();
    const activeMessages = isIncognito ? volatileIncognitoMessages : messages;
    const allMsgNodes = Array.from(chatContainer.querySelectorAll(".message"));
    const nodeIdx = allMsgNodes.indexOf(msgDiv);

    let userTurnCount = 0;
    for (let i = 0; i < nodeIdx; i++) {
      if (allMsgNodes[i].matches(".user:not(.local)")) {
        userTurnCount++;
      }
    }

    let matchedActiveIdx = -1;
    let currentUsersSeen = 0;
    for (let i = 0; i < activeMessages.length; i++) {
      if (activeMessages[i].role === "user") {
        if (currentUsersSeen === userTurnCount) {
          matchedActiveIdx = i;
          break;
        }
        currentUsersSeen++;
      }
    }

    for (let i = allMsgNodes.length - 1; i >= nodeIdx; i--) {
      allMsgNodes[i].remove();
    }

    let attachments = [];
    if (matchedActiveIdx >= 0) {
      attachments = activeMessages[matchedActiveIdx].attachments || [];
      activeMessages.splice(matchedActiveIdx);
    }

    sendMessage(newText, { images: msgDiv.sentImages || [], attachments });
  }

  saveBtn.addEventListener("click", submit);

  textarea.addEventListener("keydown", (e) => {
    if (e.key === "Enter" && !e.shiftKey) {
      e.preventDefault();
      submit();
    } else if (e.key === "Escape") {
      e.preventDefault();
      cancel();
    }
  });
}

async function regenerateSpecificAssistantTurn(assistantMsgDiv) {
  await stopAndWait();
  const allMsgNodes = Array.from(chatContainer.querySelectorAll(".message"));
  const nodeIdx = allMsgNodes.indexOf(assistantMsgDiv);
  if (nodeIdx <= 0) return;

  let precedingUserEl = null;
  let precedingUserIdx = -1;
  for (let i = nodeIdx - 1; i >= 0; i--) {
    if (allMsgNodes[i].matches(".user:not(.local)")) {
      precedingUserEl = allMsgNodes[i];
      precedingUserIdx = i;
      break;
    }
  }

  if (!precedingUserEl) return;
  const userText = precedingUserEl.dataset.rawText || precedingUserEl.querySelector(".message-content")?.textContent || "";

  let userTurnCount = 0;
  for (let i = 0; i < precedingUserIdx; i++) {
    if (allMsgNodes[i].matches(".user:not(.local)")) {
      userTurnCount++;
    }
  }

  const activeMessages = isIncognito ? volatileIncognitoMessages : messages;
  let matchedActiveIdx = -1;
  let currentUsersSeen = 0;
  for (let i = 0; i < activeMessages.length; i++) {
    if (activeMessages[i].role === "user") {
      if (currentUsersSeen === userTurnCount) {
        matchedActiveIdx = i;
        break;
      }
      currentUsersSeen++;
    }
  }

  for (let i = allMsgNodes.length - 1; i >= precedingUserIdx; i--) {
    allMsgNodes[i].remove();
  }

  let attachments = [];
  if (matchedActiveIdx >= 0) {
    attachments = activeMessages[matchedActiveIdx].attachments || [];
    activeMessages.splice(matchedActiveIdx);
  }

  sendMessage(userText, { images: precedingUserEl.sentImages || [], attachments });
}

function regenerateLastTurn() {
  const allAssistant = Array.from(chatContainer.querySelectorAll(".message.assistant"));
  if (allAssistant.length > 0) {
    const last = allAssistant[allAssistant.length - 1];
    regenerateSpecificAssistantTurn(last);
  } else {
    chatInput.focus();
  }
}

/** Runs commands like "volume 30" without the model. False if `text` isn't one. */
async function runInstant(text, shown = text) {
  isGeneratingAi = true;
  const reply = await invokeTauri("instant_command", { text }).catch(() => null);
  isGeneratingAi = false;
  if (!reply) return false;
  chatInput.value = "";
  appendMessage("user", shown);
  appendMessage("assistant", reply).querySelector(".message-sender").insertAdjacentHTML("beforeend", '<span class="instant-tag">Instant</span>');
  messages.push({ role: "user", content: shown }, { role: "assistant", content: reply });
  saveCurrentSession();
  if (autoSpeakToggle.checked) speak(reply);
  chatInput.focus();
  return true;
}

// `resend` carries an earlier message's pictures and files, for Edit and Regenerate.
async function sendMessage(text, resend = null) {
  // One reply at a time: a second turn would share the stream events and the stop button.
  if (isGeneratingAi) {
    showToastNotification("Toby Bot is still replying. Wait or press Stop first.");
    return;
  }
  if (!resend && pendingAttachments.some((a) => a.processing)) {
    showToastNotification("Still reading the attached files…");
    return;
  }
  const pictures = resend ? resend.images : pendingImages;
  const images = pictures.map((i) => i.data);
  const imageUrls = pictures.map((i) => i.url);
  const attachments = (resend ? resend.attachments : pendingAttachments).map(({ id, name, kind, summary }) => ({ id, name, kind, summary }));
  if (!text && images.length === 0 && attachments.length === 0) return;
  // Not for Regenerate or Edit: those are how to put the same words to the model instead.
  if (!resend && !isIncognito && !images.length && !attachments.length && (await runInstant(text))) return;
  if (!text) text = attachments.length ? (attachments.length === 1 ? "Here's a file." : "Here are some files.") : "What's in this image?";
  if (!resend) clearAttachments();
  const turnId = `turn_${Date.now()}_${Math.random().toString(36).slice(2, 8)}`;
  let finishTurn;
  activeTurn = { id: turnId, done: new Promise((r) => (finishTurn = r)) };

  if (!resend) chatInput.value = "";
  chatInput.disabled = true;
  sendBtn.disabled = true;
  micBtn.disabled = true;
  isGeneratingAi = true;

  if (sendBtn) sendBtn.style.display = "none";
  if (stopResponseBtn) stopResponseBtn.style.display = "inline-grid";

  const activeMessages = isIncognito ? volatileIncognitoMessages : messages;

  // Pictures aren't saved with the chat, so the bubble holds them for a resend.
  appendMessage("user", text, false, { images: imageUrls, attachments }).sentImages = pictures;
  activeMessages.push(attachments.length ? { role: "user", content: text, attachments } : { role: "user", content: text });

  const placeholder = appendMessage("assistant", "", true);
  const viz = new SpectrumWaveVisualizer(placeholder.querySelector(".generation-canvas"), placeholder);
  viz.start();

  const chosenModel = currentActiveModel || modelSelect.value || "gemma4:e4b";
  const streamTextEl = placeholder.querySelector(".stream-text");
  const tokenPill = placeholder.querySelector(".token-pill");
  const vizContainer = placeholder.querySelector(".generation-visualizer");
  const contentEl = placeholder.querySelector(".message-content");
  const genLabel = placeholder.querySelector(".gen-label");

  // Live tool activity sits between the visualizer and the reply text.
  const toolBox = document.createElement("div");
  toolBox.className = "tool-trace";
  placeholder.insertBefore(toolBox, contentEl);
  const toolRows = new Map();

  let tokenQueue = "";
  let accumulatedText = "";
  let totalTokens = 0;
  let isAiComplete = false;
  let streamRafId = null;

  function setPhase(label) {
    if (genLabel && genLabel.textContent !== label) genLabel.textContent = label;
  }

  function drainStreamQueue() {
    if (tokenQueue.length > 0) {
      const qLen = tokenQueue.length;
      let drainCount = 1;
      if (qLen > 120) drainCount = 8;
      else if (qLen > 60) drainCount = 5;
      else if (qLen > 25) drainCount = 3;
      else if (qLen > 8) drainCount = 2;

      const slice = tokenQueue.slice(0, drainCount);
      tokenQueue = tokenQueue.slice(drainCount);
      accumulatedText += slice;
      streamTextEl.textContent = accumulatedText;

      const isNearBottom = chatContainer.scrollHeight - chatContainer.scrollTop - chatContainer.clientHeight < 140;
      if (isNearBottom) {
        chatContainer.scrollTop = chatContainer.scrollHeight;
      }
    }

    if (!isAiComplete || tokenQueue.length > 0) {
      streamRafId = requestAnimationFrame(drainStreamQueue);
    }
  }

  streamRafId = requestAnimationFrame(drainStreamQueue);

  const unlisteners = [];
  if (window.__TAURI__ && window.__TAURI__.event) {
    const listen = window.__TAURI__.event.listen;
    const mine = (e) => e.payload?.turn === turnId;
    unlisteners.push(await listen("ai-chunk", (e) => {
      if (!mine(e)) return;
      const chunk = e.payload.text || "";
      tokenQueue += chunk;
      totalTokens += Math.max(1, Math.round(chunk.length / 4));
      if (tokenPill) tokenPill.textContent = `${totalTokens} tok`;
      setPhase("Writing");
      viz.impulse(chunk.length);
    }));
    unlisteners.push(await listen("ai-thinking", (e) => {
      if (!mine(e)) return;
      setPhase("Thinking");
      viz.impulse(Math.min(Number(e.payload.len) || 1, 6));
    }));
    unlisteners.push(await listen("agent-tool", (e) => {
      if (!mine(e)) return;
      const trace = e.payload?.trace;
      if (!trace) return;
      setPhase(trace.status === "awaiting" ? "Waiting for you" : "Working");
      viz.impulse(4);
      const existing = toolRows.get(trace.id);
      const row = renderToolRow(trace);
      if (existing) {
        const approval = existing.querySelector(".approval-card");
        if (approval && trace.status !== "awaiting") approval.remove();
        else if (approval) row.appendChild(approval);
        existing.replaceWith(row);
      } else {
        toolBox.appendChild(row);
      }
      toolRows.set(trace.id, row);
      chatContainer.scrollTop = chatContainer.scrollHeight;
    }));
    unlisteners.push(await listen("agent-approval", (e) => {
      if (!mine(e)) return;
      const req = e.payload?.request;
      if (!req) return;
      const row = toolRows.get(req.id);
      const card = renderApprovalCard(req);
      (row || toolBox).appendChild(card);
      chatContainer.scrollTop = chatContainer.scrollHeight;
      // The backend sends an OS notification when the window isn't in front.
    }));
  }
  const stopListening = () => unlisteners.forEach((u) => typeof u === "function" && u());

  try {
    const result = await invokeTauri("ask_ai", {
      messages: activeMessages.map(({ role, content, attachments }) => (attachments ? { role, content, attachments } : { role, content })),
      model: chosenModel,
      incognito: isIncognito,
      images,
      turnId,
    });
    const reply = result?.reply ?? "";
    const tools = result?.tools ?? [];
    isAiComplete = true;
    stopListening();

    if (tokenQueue.length > 0) {
      accumulatedText += tokenQueue;
      tokenQueue = "";
    }
    if (streamRafId) {
      cancelAnimationFrame(streamRafId);
      streamRafId = null;
    }

    viz.dampenAndStop();
    if (vizContainer) {
      vizContainer.classList.add("closing");
      setTimeout(() => {
        viz.stop();
        vizContainer.remove();
      }, 240);
    }

    placeholder.classList.remove("generating");
    placeholder.dataset.rawText = reply;
    toolBox.replaceWith(tools.length ? renderToolSummary(tools) : document.createTextNode(""));
    renderFormattedContent(contentEl, reply);
    const stored = { role: "assistant", content: reply };
    if (tools.length) stored.tools = tools;
    activeMessages.push(stored);
    if (!isIncognito) {
      saveCurrentSession();
    }

    const actionsDiv = document.createElement("div");
    actionsDiv.className = "message-actions";

    const listenBtn = document.createElement("button");
    listenBtn.type = "button";
    listenBtn.className = "speak-msg-btn";
    listenBtn.innerHTML = '<svg width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><polygon points="11 5 6 9 2 9 2 15 6 15 11 19 11 5"></polygon><path d="M19.07 4.93a10 10 0 0 1 0 14.14M15.54 8.46a5 5 0 0 1 0 7.07"></path></svg> Listen';
    listenBtn.addEventListener("click", () => speak(reply));
    actionsDiv.appendChild(listenBtn);

    const regenBtn = document.createElement("button");
    regenBtn.type = "button";
    regenBtn.className = "regenerate-msg-btn";
    regenBtn.title = "Regenerate this response with active model";
    regenBtn.innerHTML = '<svg width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><polyline points="23 4 23 10 17 10"></polyline><polyline points="1 20 1 14 7 14"></polyline><path d="M3.51 9a9 9 0 0 1 14.85-3.36L23 10M1 14l4.64 4.36A9 9 0 0 0 20.49 15"></path></svg> Regenerate';
    regenBtn.addEventListener("click", () => {
      regenerateSpecificAssistantTurn(placeholder);
    });
    actionsDiv.appendChild(regenBtn);

    placeholder.appendChild(actionsDiv);

    if (autoSpeakToggle.checked && !result?.aborted) {
      speak(reply);
    }
  } catch (err) {
    isAiComplete = true;
    stopListening();
    if (streamRafId) cancelAnimationFrame(streamRafId);
    viz.stop();
    if (vizContainer) vizContainer.remove();
    placeholder.classList.remove("generating");
    contentEl.textContent = window.tobyHome?.explainError(err) || `Error: ${err}`;
  } finally {
    isGeneratingAi = false;
    activeTurn = null;
    finishTurn();
    if (sendBtn) sendBtn.style.display = "";
    if (stopResponseBtn) stopResponseBtn.style.display = "none";
    chatInput.disabled = false;
    sendBtn.disabled = false;
    micBtn.disabled = false;
    chatInput.focus();
    chatContainer.scrollTop = chatContainer.scrollHeight;
  }
}

// -------------------------------------------------------------
// Tool activity, approvals & image attachments
// -------------------------------------------------------------
function renderToolRow(trace) {
  const row = document.createElement("div");
  row.className = `tool-row status-${trace.status}`;
  row.dataset.id = trace.id;
  const isCmd = trace.name === "run_shell";
  row.innerHTML = `
    <div class="tool-line">
      <span class="tool-dot"></span>
      <span class="tool-label${isCmd ? " mono" : ""}">${escapeHtml(trace.label || trace.name)}</span>
      ${trace.status === "denied" ? '<span class="tool-tag">skipped</span>' : ""}
      ${trace.file && trace.name === "create_document" ? '<button type="button" class="tool-btn tool-open">Open</button>' : ""}
      ${trace.file && ["apply_edits", "edit_file", "write_file"].includes(trace.name) ? '<button type="button" class="tool-btn tool-open-code">Open in Code</button>' : ""}
      ${trace.revert ? '<button type="button" class="tool-btn tool-revert">Revert</button>' : ""}
      ${trace.output ? '<span class="tool-chevron"></span>' : ""}
    </div>
    ${trace.output ? `<pre class="tool-output" hidden>${escapeHtml(trace.output)}</pre>` : ""}
  `;
  const line = row.querySelector(".tool-line");
  const out = row.querySelector(".tool-output");
  if (out) {
    line.classList.add("expandable");
    line.addEventListener("click", (e) => {
      if (e.target.closest(".tool-btn")) return;
      out.hidden = !out.hidden;
      row.classList.toggle("open", !out.hidden);
    });
  }
  row.querySelector(".tool-open")?.addEventListener("click", () => {
    invokeTauri("open_file", { path: trace.file }).catch((e) => showToastNotification(String(e)));
  });
  row.querySelector(".tool-open-code")?.addEventListener("click", () => {
    switchView("code");
    window.hermesIde?.openPath(trace.file);
  });
  const revertBtn = row.querySelector(".tool-revert");
  if (revertBtn) {
    revertBtn.addEventListener("click", async () => {
      revertBtn.disabled = true;
      try {
        const msg = await invokeTauri("revert_change", { id: trace.revert });
        revertBtn.textContent = "Reverted";
        showToastNotification(msg);
      } catch (e) {
        revertBtn.textContent = "Can't revert";
        showToastNotification(String(e));
      }
    });
  }
  return row;
}

function renderToolSummary(tools) {
  const details = document.createElement("details");
  details.className = "tool-summary";
  const failed = tools.filter((t) => t.status === "error" || t.status === "denied").length;
  const summary = document.createElement("summary");
  summary.textContent = `Used ${tools.length} tool${tools.length === 1 ? "" : "s"}${failed ? ` · ${failed} skipped` : ""}`;
  details.appendChild(summary);
  const list = document.createElement("div");
  list.className = "tool-trace";
  tools.forEach((t) => list.appendChild(renderToolRow(t)));
  details.appendChild(list);
  return details;
}

function renderDiffInto(pre, text) {
  pre.innerHTML = "";
  text.split("\n").forEach((line) => {
    const span = document.createElement("span");
    if (line.startsWith("+++") || line.startsWith("---")) span.className = "diff-meta";
    else if (line.startsWith("+")) span.className = "diff-add";
    else if (line.startsWith("-")) span.className = "diff-del";
    else if (line.startsWith("@@")) span.className = "diff-meta";
    span.textContent = line + "\n";
    pre.appendChild(span);
  });
}

function renderApprovalCard(req) {
  const isEdit = ["write_file", "edit_file", "apply_edits"].includes(req.tool);
  const card = document.createElement("div");
  card.className = "approval-card";
  card.innerHTML = `
    <div class="approval-title">${escapeHtml(req.title)}</div>
    <pre class="approval-detail"></pre>
    ${req.warning ? `<div class="approval-warn">${escapeHtml(req.warning)}</div>` : ""}
    ${isEdit ? '<input type="text" class="approval-reason" placeholder="If you deny it: why? (optional — Toby Bot learns from this)" />' : ""}
    <div class="approval-actions">
      <button type="button" class="btn btn-sm btn-primary" data-d="approve">Approve</button>
      ${req.can_always ? '<button type="button" class="btn btn-sm btn-ghost" data-d="always">Always allow</button>' : ""}
      <button type="button" class="btn btn-sm btn-ghost" data-d="deny">Deny</button>
    </div>
  `;
  const pre = card.querySelector(".approval-detail");
  if (isEdit) renderDiffInto(pre, req.detail);
  else pre.textContent = req.detail;
  card.querySelectorAll("[data-d]").forEach((btn) => {
    btn.addEventListener("click", async () => {
      card.querySelectorAll("button").forEach((b) => (b.disabled = true));
      const decision = btn.dataset.d;
      const reason = decision === "deny" ? card.querySelector(".approval-reason")?.value.trim() || null : null;
      const ok = await invokeTauri("resolve_approval", { id: req.id, decision, reason }).catch(() => false);
      const verdict = !ok ? "Expired" : decision === "deny" ? "Denied" : "Approved";
      card.querySelector(".approval-actions").innerHTML = `<span class="approval-verdict">${verdict}</span>`;
      setTimeout(() => card.remove(), 900);
    });
  });
  return card;
}

let pendingImages = [];
let pendingAttachments = [];
let visionCache = {};

const KIND_ICON = {
  audio: "♪", video: "▶", pdf: "PDF", document: "DOC", presentation: "PPT", spreadsheet: "XLS", code: "</>", text: "TXT", archive: "ZIP", image: "IMG", other: "FILE",
};

function renderAttachmentChips(list) {
  const strip = document.createElement("div");
  strip.className = "msg-attachments";
  list.forEach((a) => {
    const chip = document.createElement("div");
    chip.className = "file-chip";
    chip.title = a.summary ? `${a.name} · ${a.summary}` : a.name;
    chip.innerHTML = `<span class="file-chip-kind"></span><span class="file-chip-name"></span><span class="file-chip-meta"></span>`;
    chip.querySelector(".file-chip-kind").textContent = KIND_ICON[a.kind] || "FILE";
    chip.querySelector(".file-chip-name").textContent = a.name;
    chip.querySelector(".file-chip-meta").textContent = a.summary || "";
    strip.appendChild(chip);
  });
  return strip;
}

function acceptAttachment(a) {
  if (a.images && a.images.length) {
    a.images.slice(0, 4).forEach((data) => pendingImages.push({ url: `data:image/jpeg;base64,${data}`, data }));
  }
  // An image a vision model will look at needs no text chip.
  if (a.kind === "image" && a.images && a.images.length && !a.text_path) return;
  pendingAttachments.push({ id: a.id, name: a.name, kind: a.kind, summary: a.summary, note: a.note });
  if (a.note) showToastNotification(`${a.name}: ${a.note}`);
}

/// Files from disk (picker, drag-and-drop).
async function attachPaths(paths) {
  if (!paths || !paths.length) return;
  const vision = await modelHasVision(currentActiveModel);
  const placeholders = paths.map((p) => ({ processing: true, name: p.split("/").pop(), kind: "other" }));
  pendingAttachments.push(...placeholders);
  renderAttachStrip();
  try {
    const results = await invokeTauri("attach_paths", { paths, incognito: isIncognito, vision });
    pendingAttachments = pendingAttachments.filter((a) => !placeholders.includes(a));
    (results || []).forEach((r) => (r.attachment ? acceptAttachment(r.attachment) : showToastNotification(`${r.name}: ${r.error}`)));
  } catch (e) {
    pendingAttachments = pendingAttachments.filter((a) => !placeholders.includes(a));
    showToastNotification(String(e));
  }
  renderAttachStrip();
  chatInput.focus();
}

/// A pasted or picked file without a path: sent as bytes.
async function attachFileObject(file) {
  const placeholder = { processing: true, name: file.name || "pasted file", kind: "other" };
  pendingAttachments.push(placeholder);
  renderAttachStrip();
  try {
    if (file.size > 200 * 1024 * 1024) throw new Error("Files over 200 MB: use the attach button so they're read from disk.");
    const data = await new Promise((resolve, reject) => {
      const r = new FileReader();
      r.onload = () => resolve(String(r.result).split(",")[1] || "");
      r.onerror = () => reject(r.error);
      r.readAsDataURL(file);
    });
    const vision = await modelHasVision(currentActiveModel);
    const a = await invokeTauri("attach_bytes", { name: file.name || "pasted", data, mime: file.type || null, incognito: isIncognito, vision });
    pendingAttachments = pendingAttachments.filter((x) => x !== placeholder);
    acceptAttachment(a);
  } catch (e) {
    pendingAttachments = pendingAttachments.filter((x) => x !== placeholder);
    showToastNotification(`${file.name || "File"}: ${e.message || e}`);
  }
  renderAttachStrip();
}

async function modelHasVision(model) {
  if (!(model in visionCache)) {
    const caps = await invokeTauri("model_capabilities", { model }).catch(() => []);
    visionCache[model] = Array.isArray(caps) && caps.includes("vision");
  }
  return visionCache[model];
}

function renderImageThumbs(urls) {
  const strip = document.createElement("div");
  strip.className = "msg-images";
  urls.forEach((u) => {
    const img = document.createElement("img");
    img.src = u;
    img.alt = "";
    strip.appendChild(img);
  });
  return strip;
}

// Downscales to at most 1600px and re-encodes as JPEG so big screenshots stay small.
function fileToJpeg(file) {
  return new Promise((resolve, reject) => {
    const url = URL.createObjectURL(file);
    const img = new Image();
    img.onload = () => {
      const scale = Math.min(1, 1600 / Math.max(img.width, img.height));
      const canvas = document.createElement("canvas");
      canvas.width = Math.round(img.width * scale);
      canvas.height = Math.round(img.height * scale);
      canvas.getContext("2d").drawImage(img, 0, 0, canvas.width, canvas.height);
      URL.revokeObjectURL(url);
      const dataUrl = canvas.toDataURL("image/jpeg", 0.86);
      resolve({ url: dataUrl, data: dataUrl.split(",")[1] });
    };
    img.onerror = () => {
      URL.revokeObjectURL(url);
      reject(new Error("Not an image"));
    };
    img.src = url;
  });
}

async function addAttachments(files) {
  const all = Array.from(files);
  const vision = await modelHasVision(currentActiveModel);
  // Images for a vision model are scaled here; everything else (and images for models that
  // can't see, which get OCR) goes through the backend.
  for (const f of all.slice(0, 10)) {
    if (f.type.startsWith("image/") && vision && pendingImages.length < 4) {
      try {
        pendingImages.push(await fileToJpeg(f));
      } catch (e) {}
    } else {
      await attachFileObject(f);
    }
  }
  renderAttachStrip();
  chatInput.focus();
}

function renderAttachStrip() {
  const strip = document.getElementById("attach-strip");
  if (!strip) return;
  strip.innerHTML = "";
  strip.hidden = pendingImages.length === 0 && pendingAttachments.length === 0;
  pendingAttachments.forEach((a, i) => {
    const chip = document.createElement("div");
    chip.className = `file-chip removable${a.processing ? " processing" : ""}`;
    chip.title = a.note || a.summary || a.name;
    chip.innerHTML = `<span class="file-chip-kind"></span><span class="file-chip-name"></span><span class="file-chip-meta"></span><button type="button" title="Remove">✕</button>`;
    chip.querySelector(".file-chip-kind").textContent = a.processing ? "…" : KIND_ICON[a.kind] || "FILE";
    chip.querySelector(".file-chip-name").textContent = a.name;
    chip.querySelector(".file-chip-meta").textContent = a.processing ? "Reading…" : a.summary || "";
    chip.querySelector("button").addEventListener("click", () => {
      pendingAttachments.splice(i, 1);
      renderAttachStrip();
    });
    strip.appendChild(chip);
  });
  pendingImages.forEach((img, i) => {
    const chip = document.createElement("div");
    chip.className = "attach-chip";
    chip.innerHTML = `<img src="${img.url}" alt="" /><button type="button" title="Remove">✕</button>`;
    chip.querySelector("button").addEventListener("click", () => {
      pendingImages.splice(i, 1);
      renderAttachStrip();
    });
    strip.appendChild(chip);
  });
  chatInput.required = pendingImages.length === 0 && pendingAttachments.length === 0;
}

function clearAttachments() {
  pendingImages = [];
  pendingAttachments = [];
  renderAttachStrip();
}

function initAttachments() {
  const btn = document.getElementById("attach-btn");
  const input = document.getElementById("attach-input");
  if (btn && input) {
    // The native picker gives real paths, so big audio/video is read in place.
    btn.addEventListener("click", async () => {
      if (!window.__TAURI__) return input.click();
      const paths = await invokeTauri("pick_files").catch(() => null);
      if (paths && paths.length) attachPaths(paths);
    });
    input.addEventListener("change", () => {
      addAttachments(input.files);
      input.value = "";
    });
  }
  // Files dropped on the window: open them in the editor on the Code view, attach them elsewhere.
  const ev = window.__TAURI__?.event;
  if (ev) {
    ev.listen("tauri://drag-drop", (e) => {
      const paths = e.payload?.paths || [];
      document.getElementById("chat-panel")?.classList.remove("drag-over");
      if (!paths.length) return;
      if (isVisibleView("code")) window.hermesIde?.openPaths(paths);
      else attachPaths(paths);
    });
    ev.listen("tauri://drag-enter", () => {
      if (!isVisibleView("code")) document.getElementById("chat-panel")?.classList.add("drag-over");
    });
    ev.listen("tauri://drag-leave", () => document.getElementById("chat-panel")?.classList.remove("drag-over"));
  }
  chatInput.addEventListener("paste", (e) => {
    const files = Array.from(e.clipboardData?.items || [])
      .filter((it) => it.kind === "file")
      .map((it) => it.getAsFile())
      .filter(Boolean);
    if (files.length) {
      e.preventDefault();
      addAttachments(files);
    }
  });
  const panel = document.getElementById("chat-panel");
  if (panel) {
    panel.addEventListener("dragover", (e) => {
      if (Array.from(e.dataTransfer?.items || []).some((i) => i.kind === "file")) {
        e.preventDefault();
        panel.classList.add("drag-over");
      }
    });
    panel.addEventListener("dragleave", () => panel.classList.remove("drag-over"));
    panel.addEventListener("drop", (e) => {
      panel.classList.remove("drag-over");
      if (e.dataTransfer?.files?.length) {
        e.preventDefault();
        addAttachments(e.dataTransfer.files);
      }
    });
  }
}

// -------------------------------------------------------------
// Session Persistence & Management
// -------------------------------------------------------------
let currentSessionId = `session_${Date.now()}`;

async function saveCurrentSession() {
  if (isIncognito) return; // Strict zero-disk persistence in Incognito mode
  if (!messages || messages.length === 0) return;
  try {
    await invokeTauri("save_chat_session", {
      sessionId: currentSessionId,
      title: null,
      messages: messages,
    });
    refreshSessionsBadge();
  } catch (e) {
    console.warn("Could not save session:", e);
  }
}

async function refreshSessionsBadge() {
  try {
    const list = await invokeTauri("list_chat_sessions");
    const count = list ? list.length : 0;
    const badge = document.getElementById("sessions-count-badge");
    if (badge) badge.textContent = count;
    const sidebarBadge = document.getElementById("sidebar-sessions-count");
    if (sidebarBadge) sidebarBadge.textContent = count;
  } catch (e) {}
}

async function initSessions() {
  try {
    const latest = await invokeTauri("get_latest_chat_session");
    if (latest && latest.messages && latest.messages.length > 0) {
      currentSessionId = latest.id;
      messages.length = 0;
      chatContainer.innerHTML = "";
      for (const m of latest.messages) {
        messages.push(m);
        appendMessage(m.role, m.content, false, m);
      }
    }
    refreshSessionsBadge();
  } catch (e) {
    console.warn("Could not load latest session:", e);
  }
}

async function startNewChat() {
  await stopAndWait();
  if (isIncognito) {
    burnIncognitoSession(true);
    return;
  }
  currentSessionId = `session_${Date.now()}`;
  messages.length = 0;
  chatContainer.innerHTML = "";
  window.tobyHome?.render();
  showToastNotification("New conversation started");
}

// -------------------------------------------------------------
// Air-Gapped Incognito Mode (RAM-Only & Zero-Egress)
// -------------------------------------------------------------
async function toggleIncognitoMode() {
  await stopAndWait();
  isIncognito = !isIncognito;

  const appContainer = document.querySelector(".app-container");
  const incognitoBtn = document.getElementById("incognito-toggle-btn");
  const burnBtn = document.getElementById("burn-session-btn");
  const incognitoBanner = document.getElementById("incognito-banner");

  if (isIncognito) {
    // 1. Stash current persistent session in memory
    persistentSavedMessages = [...messages];

    // 2. Activate UI stealth mode
    if (appContainer) appContainer.classList.add("incognito-active");
    if (incognitoBtn) incognitoBtn.classList.add("active");
    if (burnBtn) burnBtn.style.display = "inline-flex";
    if (incognitoBanner) incognitoBanner.style.display = "flex";

    // 3. Clear DOM and initialize volatile RAM session
    chatContainer.innerHTML = "";
    volatileIncognitoMessages.length = 0;

    const welcome = "Incognito on. This chat lives in RAM only — nothing is saved.";
    appendMessage("assistant", welcome);
    // Note: Do NOT push welcome into volatileIncognitoMessages so the AI model's prompt history is not poisoned by disclaimer text

    chatInput.placeholder = "Incognito (RAM-only, zero disk/network)...";
    showToastNotification("Incognito Mode Active: Volatile RAM only");
  } else {
    // 1. Scrub volatile memory and temporary RAM files
    await burnIncognitoSession(false);

    // 2. Deactivate UI stealth mode
    if (appContainer) appContainer.classList.remove("incognito-active");
    if (incognitoBtn) incognitoBtn.classList.remove("active");
    if (burnBtn) burnBtn.style.display = "none";
    if (incognitoBanner) incognitoBanner.style.display = "none";

    // 3. Restore persistent session
    chatContainer.innerHTML = "";
    messages.length = 0;
    for (const m of persistentSavedMessages) {
      messages.push(m);
      appendMessage(m.role, m.content, false, m);
    }

    window.tobyHome?.render();
    chatInput.placeholder = "Message Toby Bot, or type / for commands";
    showToastNotification("Exited Incognito Mode: Persistent session restored");
  }
}

async function burnIncognitoSession(showConfirmation = true) {
  await stopAndWait();
  // 1. Scrub volatile RAM arrays
  volatileIncognitoMessages.length = 0;

  // 2. Unlink any /dev/shm temporary audio artifacts
  try {
    await invokeTauri("purge_incognito_ram");
  } catch (e) {
    console.warn("Could not purge RAM artifacts:", e);
  }

  // 3. Reset chat DOM
  chatContainer.innerHTML = "";
  const scrubbedMsg = "Session burned. Nothing left behind.";
  appendMessage("assistant", scrubbedMsg);
  // Note: Do NOT push scrubbedMsg into volatileIncognitoMessages to prevent LLM prompt repetition

  if (showConfirmation) {
    chatInput.placeholder = "RAM buffer scrubbed clean. Type to continue in Incognito...";
    showToastNotification("RAM scrubbed and buffer wiped clean");
  }
}

function initIncognitoControls() {
  const incognitoBtn = document.getElementById("incognito-toggle-btn");
  if (incognitoBtn) {
    incognitoBtn.addEventListener("click", () => {
      toggleIncognitoMode();
    });
  }

  const burnBtn = document.getElementById("burn-session-btn");
  if (burnBtn) {
    burnBtn.addEventListener("click", () => {
      burnIncognitoSession(true);
    });
  }

  const bannerBurnBtn = document.getElementById("banner-burn-btn");
  if (bannerBurnBtn) {
    bannerBurnBtn.addEventListener("click", () => {
      burnIncognitoSession(true);
    });
  }
}

// Deletes a saved chat. If it is the open one it is cleared too, or the next save would restore it.
async function deleteSession(id) {
  const isOpen = id === currentSessionId;
  if (isOpen) await stopAndWait();
  await invokeTauri("delete_chat_session", { sessionId: id });
  if (!isOpen) return;
  currentSessionId = `session_${Date.now()}`;
  if (isIncognito) {
    persistentSavedMessages = [];
    return;
  }
  messages.length = 0;
  chatContainer.innerHTML = "";
  window.tobyHome?.render();
}

// Replaces the chat with a saved session (after the running reply, if any, is recorded).
async function openSession(id) {
  if (isIncognito) {
    showToastNotification("Turn incognito off to open saved chats.");
    return null;
  }
  await stopAndWait();
  const loaded = await invokeTauri("load_chat_session", { sessionId: id });
  if (!loaded) return null;
  currentSessionId = loaded.id;
  messages.length = 0;
  chatContainer.innerHTML = "";
  for (const m of loaded.messages) {
    messages.push(m);
    appendMessage(m.role, m.content, false, m);
  }
  return loaded;
}

async function openSessionsModal() {
  const modal = document.getElementById("sessions-modal");
  const listContainer = document.getElementById("sessions-list-container");
  if (!modal || !listContainer) return;

  modal.style.display = "flex";
  listContainer.innerHTML = "<div class='empty-facts-notice'>Loading sessions...</div>";

  try {
    const list = await invokeTauri("list_chat_sessions");
    if (!list || list.length === 0) {
      listContainer.innerHTML = "<div class='empty-facts-notice'>No saved conversations yet. Start chatting to auto-save!</div>";
      return;
    }

    listContainer.innerHTML = "";
    list.forEach(sess => {
      const item = document.createElement("div");
      item.className = "session-item";
      const isCurrent = sess.id === currentSessionId;

      item.innerHTML = `
        <div class="session-info">
          <div class="session-title">${isCurrent ? '<span class="status-dot on"></span>' : ''}${escapeHtml(sess.title)}</div>
          <div class="session-meta"><span>${Number(sess.message_count)} messages</span><span>${escapeHtml(String(sess.updated_at))}</span></div>
        </div>
        <div class="session-actions">
          <button type="button" class="btn-session-load load-sess-btn" data-id="${escapeHtml(sess.id)}">Open</button>
          <button type="button" class="btn-session-del del-sess-btn" data-id="${escapeHtml(sess.id)}">Delete</button>
        </div>
      `;
      listContainer.appendChild(item);
    });

    listContainer.querySelectorAll(".load-sess-btn").forEach(btn => {
      btn.addEventListener("click", async () => {
        const id = btn.dataset.id;
        try {
          const loaded = await openSession(id);
          if (loaded) {
            modal.style.display = "none";
            showToastNotification(`Loaded: ${loaded.title}`);
          }
        } catch (e) {
          alert("Failed to load session: " + e);
        }
      });
    });

    listContainer.querySelectorAll(".del-sess-btn").forEach(btn => {
      btn.addEventListener("click", async () => {
        const id = btn.dataset.id;
        await deleteSession(id);
        openSessionsModal();
        refreshSessionsBadge();
      });
    });

  } catch (err) {
    listContainer.innerHTML = `<div class='empty-facts-notice'>Error loading sessions: ${err}</div>`;
  }
}

// -------------------------------------------------------------
// Interactive Subagent Tool Call & Dispatch Approval Gate
// -------------------------------------------------------------
function renderDispatchApprovalCard(proposal, targetContainer = null) {
  const card = document.createElement("div");
  card.className = "dispatch-approval-card";
  card.id = `proposal-${proposal.call_id}`;

  const isClaude = proposal.tool_name.toLowerCase().includes("claude");
  const engineTitle = isClaude ? "Claude Code" : "Antigravity";
  const rulesListHtml = (proposal.injected_rules || []).map(r => `<li>${escapeHtml(r)}</li>`).join("");

  card.innerHTML = `
    <div class="dispatch-header">
      <div class="dispatch-title-wrap">
        <span class="dispatch-title">Approve task?</span>
        <span class="dispatch-engine-badge">${engineTitle}</span>
      </div>
      <span class="dispatch-dir-badge">${escapeHtml(proposal.directory || "~/hermes-scratch")}</span>
    </div>

    <div class="dispatch-task-box">
      <strong>Task to Execute:</strong>
      <div style="margin-top: 4px;">${escapeHtml(proposal.task)}</div>
    </div>

    ${proposal.injected_rules && proposal.injected_rules.length > 0 ? `
      <div>
        <button type="button" class="dispatch-rules-toggle" id="toggle-rules-${proposal.call_id}">
          <span>${proposal.injected_rules.length} rules attached ▾</span>
        </button>
        <div class="dispatch-rules-box" id="rules-box-${proposal.call_id}" style="display: none;">
          <ul>${rulesListHtml}</ul>
        </div>
      </div>
    ` : ''}

    <div class="dispatch-actions" id="actions-${proposal.call_id}">
      <button type="button" class="btn-dispatch-approve" id="approve-${proposal.call_id}">
        <svg width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.5"><polyline points="20 6 9 17 4 12"></polyline></svg>
        Approve
      </button>
      <button type="button" class="btn-dispatch-deny" id="deny-${proposal.call_id}">
        Deny
      </button>
    </div>

    <div class="dispatch-output-box" id="output-${proposal.call_id}" style="display: none;"></div>
  `;

  const mount = targetContainer || chatContainer;
  mount.appendChild(card);
  mount.scrollTop = mount.scrollHeight;

  const toggleBtn = card.querySelector(`#toggle-rules-${proposal.call_id}`);
  const rulesBox = card.querySelector(`#rules-box-${proposal.call_id}`);
  if (toggleBtn && rulesBox) {
    toggleBtn.addEventListener("click", () => {
      const isHidden = rulesBox.style.display === "none";
      rulesBox.style.display = isHidden ? "block" : "none";
      toggleBtn.textContent = isHidden ? `Hide rules ▴` : `${proposal.injected_rules.length} rules attached ▾`;
    });
  }

  const approveBtn = card.querySelector(`#approve-${proposal.call_id}`);
  const denyBtn = card.querySelector(`#deny-${proposal.call_id}`);
  const outputBox = card.querySelector(`#output-${proposal.call_id}`);
  const actionsWrap = card.querySelector(`#actions-${proposal.call_id}`);

  if (approveBtn) {
    approveBtn.addEventListener("click", async () => {
      approveBtn.disabled = true;
      denyBtn.disabled = true;
      try {
        await invokeTauri("start_dispatch", { callId: proposal.call_id });
        actionsWrap.innerHTML = `<span class="approval-verdict">Running in the background · you'll get a notification</span>`;
        renderDispatchJobs();
      } catch (err) {
        actionsWrap.innerHTML = `<span style="color: var(--danger); font-size: 13px;">${escapeHtml(String(err))}</span>`;
      }
      if (outputBox) outputBox.remove();
    });
  }

  if (denyBtn) {
    denyBtn.addEventListener("click", () => {
      actionsWrap.innerHTML = `<span style="color: var(--text-3); font-size: 13px;">Denied</span>`;
      const replyText = "Dispatch request denied. No changes were made to external repositories.";
      appendMessage("assistant", replyText);
      messages.push({ role: "assistant", content: replyText });
      saveCurrentSession();
    });
  }
}

async function renderDispatchView() {
  try {
    const rules = await invokeTauri("get_dispatch_rules");
    const chipsContainer = document.getElementById("injected-rules-chips");
    if (chipsContainer) {
      chipsContainer.innerHTML = "";
      if (!rules || rules.length === 0) {
        chipsContainer.innerHTML = "";
      } else {
        rules.forEach(r => {
          const chip = document.createElement("span");
          chip.className = "rule-chip";
          chip.textContent = r;
          chipsContainer.appendChild(chip);
        });
      }
    }
  } catch (e) {
    console.error("Failed to load dispatch rules:", e);
  }
}

function initDispatchView() {
  const form = document.getElementById("dispatch-task-form");
  const viewMemBtn = document.getElementById("dispatch-view-memory-btn");
  if (viewMemBtn) {
    viewMemBtn.addEventListener("click", () => switchView("context"));
  }
  if (!form) return;

  form.addEventListener("submit", async (e) => {
    e.preventDefault();
    if (isIncognito) {
      alert("External subagent dispatches are prohibited while Air-Gapped Incognito Mode is active.");
      return;
    }
    const engine = document.getElementById("dispatch-engine-select").value;
    const dir = document.getElementById("dispatch-dir-input").value.trim() || null;
    const prompt = document.getElementById("dispatch-prompt-input").value.trim();
    if (!prompt) return;

    try {
      const proposal = await invokeTauri("propose_dispatch", {
        toolName: engine,
        task: prompt,
        directory: dir,
      });

      const container = document.getElementById("dispatch-proposals-container");
      const emptyNotice = container.querySelector(".empty-facts-notice");
      if (emptyNotice) emptyNotice.remove();

      renderDispatchApprovalCard(proposal, container);
      document.getElementById("dispatch-prompt-input").value = "";
      showToastNotification("Subagent execution proposal created. Approve below to run.");
    } catch (err) {
      alert("Failed to propose dispatch: " + err);
    }
  });
}

// -------------------------------------------------------------
// Slash Commands & Input Handling
// -------------------------------------------------------------
async function handleLearnCommand(text, target = "memory") {
  chatInput.value = "";
  if (isIncognito) {
    appendMessage("assistant", "Permanent learning (`/learn`, `/remember`) is disabled while Air-Gapped Incognito Mode is active to prevent disk writes. Toggle Incognito off to save permanent rules.");
    return;
  }
  if (!text) {
    appendMessage("assistant", `Usage: \`/learn <rule or negative constraint>\` to teach Toby Bot a permanent rule for \`MEMORY.md\`, or \`/remember <fact>\` for \`USER.md\`.`);
    return;
  }

  try {
    await invokeTauri("learn_rule", { rule: text, target });
    appendMessage("user", `/${target === 'memory' ? 'learn' : 'remember'} ${text}`, false, { local: true });
    appendMessage("assistant", `Rule saved to \`${target === 'memory' ? 'MEMORY.md' : 'USER.md'}\`: **"${text}"**\nI will adhere to this across all future turns and dispatches.`, false, { local: true });
    refreshContextBadge();
    saveCurrentSession();
  } catch (e) {
    appendMessage("assistant", `Failed to learn rule: ${e}`);
  }
}

async function handleDispatchCommand(arg) {
  chatInput.value = "";
  if (isIncognito) {
    appendMessage("assistant", "External subagent dispatches are prohibited while Air-Gapped Incognito Mode is active to ensure zero network egress and zero file system modifications.");
    return;
  }
  if (!arg) {
    appendMessage("assistant", `Usage: \`/dispatch [claude|agy] <task description>\``);
    return;
  }

  let tool = "claude_code";
  let task = arg;
  if (arg.toLowerCase().startsWith("claude ")) {
    tool = "claude_code";
    task = arg.slice(7).trim();
  } else if (arg.toLowerCase().startsWith("agy ") || arg.toLowerCase().startsWith("antigravity ")) {
    tool = "antigravity";
    task = arg.slice(arg.indexOf(" ") + 1).trim();
  }

  appendMessage("user", `/dispatch ${tool} ${task}`, false, { local: true });
  try {
    const proposal = await invokeTauri("propose_dispatch", {
      toolName: tool,
      task: task,
      directory: null,
    });
    renderDispatchApprovalCard(proposal);
  } catch (e) {
    appendMessage("assistant", `Dispatch proposal error: ${e}`);
  }
}

/** The plain instant command behind a slash command, or null if it isn't one of those. */
function instantPhrase(name, arg) {
  switch (name) {
    case "open": return `open ${arg}`;
    case "volume": return `volume ${arg}`;
    case "brightness": return `brightness ${arg}`;
    case "workspace": return `workspace ${arg}`;
    case "play": return "play music";
    case "pause": return "pause";
    case "next": return "next song";
    case "mute":
    case "unmute": return name;
    case "remind": return /^(in |to )/i.test(arg) ? `remind me ${arg}` : `remind me to ${arg}`;
    case "timer": return `set a timer for ${/^\d+$/.test(arg) ? `${arg} minutes` : arg}`;
    default: return null;
  }
}

async function runSlashInstant(command, phrase, typed) {
  if (isGeneratingAi) return showToastNotification("Toby Bot is still replying. Wait or press Stop first.");
  if (isIncognito) return showToastNotification("Turn incognito off to use this command.");
  if (await runInstant(phrase, typed)) return;
  // Nothing ran: leave the text in the box to be corrected.
  showToastNotification(command.name === "open" ? "No app or folder by that name." : `Try ${window.slashCommands.usage(command)}`);
}

chatForm.addEventListener("submit", (e) => {
  e.preventDefault();
  const text = chatInput.value.trim();
  if (!text && pendingImages.length === 0 && pendingAttachments.length === 0) return;

  if (text.startsWith("/")) {
    const parts = text.split(" ");
    const cmd = parts[0].toLowerCase();
    const arg = text.slice(cmd.length).trim();
    const command = window.slashCommands.find(cmd.slice(1));

    // A lone unknown word is a mistyped command; "/home/me/file" goes to the model.
    if (!command && /^\/[a-z]+$/.test(cmd)) {
      showToastNotification(`There is no ${cmd}. Type /help to see the commands.`);
      return;
    }
    if (command?.needs && !arg) {
      showToastNotification(`Type it like this: ${window.slashCommands.usage(command)}`);
      return;
    }
    const phrase = command && instantPhrase(command.name, arg);
    if (phrase) {
      runSlashInstant(command, phrase, text);
      return;
    }
    if (cmd === "/help") {
      chatInput.value = "";
      appendMessage("assistant", window.slashCommands.help(), false, { local: true });
      return;
    }
    if (cmd === "/incognito") {
      chatInput.value = "";
      toggleIncognitoMode();
      return;
    }

    if (cmd === "/mycontext" || cmd === "/context") {
      chatInput.value = "";
      switchView("context");
      return;
    }
    if (cmd === "/learn" || cmd === "/rule") {
      handleLearnCommand(arg, "memory");
      return;
    }
    if (cmd === "/remember" || cmd === "/profile") {
      handleLearnCommand(arg, "user");
      return;
    }
    if (cmd === "/dispatch") {
      if (!arg) {
        chatInput.value = "";
        switchView("dispatch");
      } else {
        handleDispatchCommand(arg);
      }
      return;
    }
    if (cmd === "/intake") {
      chatInput.value = "";
      switchView("intake");
      if (arg) {
        const nameInput = document.getElementById("intake-name-input");
        if (nameInput) nameInput.value = arg;
      }
      return;
    }
    if (cmd === "/cron") {
      chatInput.value = "";
      switchView("cron");
      return;
    }
    if (cmd === "/model" || cmd === "/switch" || cmd === "/load") {
      chatInput.value = "";
      if (arg) {
        const target = installedModels.find(
          (m) =>
            m.name.toLowerCase().includes(arg.toLowerCase()) ||
            m.display_name.toLowerCase().includes(arg.toLowerCase())
        );
        if (target) {
          switchModelHandler(target.name);
          showToastNotification(`Switched active model to ${target.display_name}`);
        } else {
          showToastNotification(`No installed model matching '${arg}' found.`);
        }
      } else {
        displayChatModelPicker();
      }
      return;
    }
    if (cmd === "/models") {
      chatInput.value = "";
      switchView("models");
      return;
    }
    if (cmd === "/sessions" || cmd === "/history") {
      chatInput.value = "";
      switchView("sessions");
      return;
    }
    if (cmd === "/terminal") {
      chatInput.value = "";
      switchView("terminal");
      return;
    }
    if (cmd === "/split") {
      chatInput.value = "";
      switchView("split");
      return;
    }
    if (cmd === "/chat") {
      chatInput.value = "";
      switchView("chat");
      return;
    }
    if (cmd === "/clear" || cmd === "/new") {
      startNewChat();
      return;
    }
    if (cmd === "/tasks" || cmd === "/todo") {
      chatInput.value = "";
      if (arg) {
        invokeTauri("task_add", { title: arg }).then(() => showToastNotification("Task added"));
      } else {
        switchView("tasks");
      }
      return;
    }
    if (cmd === "/settings" || cmd === "/discord") {
      chatInput.value = "";
      switchView("settings");
      if (cmd === "/discord") showPrefsPane("discord");
      return;
    }
    if (cmd === "/capture") {
      chatInput.value = "";
      invokeTauri("open_capture_window");
      return;
    }
    if (cmd === "/focus") {
      chatInput.value = "";
      const m = arg.match(/^(\d+)\s*(.*)$/);
      const minutes = m ? parseInt(m[1], 10) : 25;
      const task = (m ? m[2] : arg).trim() || "Focus block";
      invokeTauri("focus_start", { task, minutes, checkinMinutes: Math.min(10, minutes) });
      return;
    }
    if (cmd === "/undo") {
      chatInput.value = "";
      undoLastTurn();
      return;
    }
  }

  sendMessage(text);
});

// -------------------------------------------------------------
// 7. Personal Context & Learning System (/mycontext)
// -------------------------------------------------------------
let cachedContext = null;
let toastTimeout = null;
let lastLearnedItem = null;

async function refreshContextBadge() {
  try {
    const data = await invokeTauri("get_personal_context");
    if (data) {
      cachedContext = data;
      const count = (data.user_facts?.length || 0) + (data.memory_facts?.length || 0);
      if (contextCountBadge) contextCountBadge.textContent = count;
      if (userFactsTabCount) userFactsTabCount.textContent = data.user_facts?.length || 0;
      if (memoryFactsTabCount) memoryFactsTabCount.textContent = data.memory_facts?.length || 0;
      const sidebarBadge = document.getElementById("sidebar-context-count");
      if (sidebarBadge) sidebarBadge.textContent = count;
    }
  } catch (e) {
    console.error("Failed to load personal context:", e);
  }
}

function showLearningToast(fact, target = "memory", category = "") {
  if (!learningToast || !toastFactText) return;
  lastLearnedItem = { fact, target, category };
  const titleEl = document.getElementById("toast-title");
  if (titleEl) {
    titleEl.textContent =
      target === "coding" ? `Learned a coding rule${category && category !== "general" ? ` (${category})` : ""}` : target === "memory" ? "Learned a rule" : "Learned about you";
  }
  const undoBtn = document.getElementById("toast-undo-btn");
  if (undoBtn) undoBtn.style.display = "";
  clearTimeout(noticeTimer);
  toastFactText.textContent = fact;
  learningToast.style.display = "flex";

  clearTimeout(toastTimeout);
  toastTimeout = setTimeout(() => {
    if (learningToast) learningToast.style.display = "none";
  }, 7000);
}

const toastUndoBtn = document.getElementById("toast-undo-btn");
if (toastUndoBtn) {
  toastUndoBtn.addEventListener("click", async () => {
    if (!lastLearnedItem) return;
    try {
      if (lastLearnedItem.target === "coding") {
        await invokeTauri("coding_rule_remove", { section: lastLearnedItem.category || "general", rule: lastLearnedItem.fact });
        showToastNotification(`Undone: removed "${lastLearnedItem.fact}"`);
        if (learningToast) learningToast.style.display = "none";
        lastLearnedItem = null;
        renderCodingRules();
        return;
      }
      await invokeTauri("delete_personal_fact", { index: 0, target: lastLearnedItem.target, fact: lastLearnedItem.fact });
      showToastNotification(`Undone: Removed "${lastLearnedItem.fact}"`);
      if (learningToast) learningToast.style.display = "none";
      lastLearnedItem = null;
      refreshContextBadge();
    } catch (e) {
      console.warn("Undo error:", e);
    }
  });
}

function renderFactsList(container, facts, target) {
  if (!container) return;
  container.innerHTML = "";

  if (!facts || facts.length === 0) {
    container.innerHTML = `<div class="empty-facts-notice">Nothing yet.</div>`;
    return;
  }

  facts.forEach((fact, index) => {
    const card = document.createElement("div");
    card.className = "fact-card";

    const contentWrap = document.createElement("div");
    contentWrap.className = "fact-content-wrap";

    const bullet = document.createElement("span");
    bullet.className = "fact-bullet";
    bullet.textContent = "•";

    const text = document.createElement("span");
    text.className = "fact-text";
    text.textContent = fact;

    contentWrap.appendChild(bullet);
    contentWrap.appendChild(text);

    const deleteBtn = document.createElement("button");
    deleteBtn.className = "fact-delete-btn";
    deleteBtn.title = "Delete this fact";
    deleteBtn.innerHTML = `✕`;

    deleteBtn.addEventListener("click", async () => {
      try {
        // By text, so a list that changed since it was drawn can't delete the wrong entry.
        const updated = await invokeTauri("delete_personal_fact", { index, target, fact });
        if (target === "user") {
          if (cachedContext) cachedContext.user_facts = updated;
          renderFactsList(userFactsList, updated, "user");
        } else {
          if (cachedContext) cachedContext.memory_facts = updated;
          renderFactsList(memoryFactsList, updated, "memory");
        }
        refreshContextBadge();
      } catch (err) {
        alert("Failed to delete fact: " + err);
      }
    });

    card.appendChild(contentWrap);
    card.appendChild(deleteBtn);
    container.appendChild(card);
  });
}

// Unsaved raw editor text per file, kept across redraws and restarts.
const DRAFT_KEY = "hermes_memory_drafts";
const rawDrafts = JSON.parse(localStorage.getItem(DRAFT_KEY) || "{}");
const rawMode = () => (rawEditorSelect?.value === "memory" ? "memory" : "user");

function fillRawEditor() {
  if (!rawContextTextarea || !cachedContext) return;
  const saved = rawMode() === "memory" ? cachedContext.agent_memory : cachedContext.user_profile;
  rawContextTextarea.value = rawDrafts[rawMode()] ?? saved ?? "";
  markRawDraft();
}

function markRawDraft() {
  if (saveRawContextBtn) saveRawContextBtn.textContent = rawDrafts[rawMode()] === undefined ? "Save" : "Save changes";
}

function storeRawDrafts() {
  localStorage.setItem(DRAFT_KEY, JSON.stringify(rawDrafts));
}

rawContextTextarea?.addEventListener("input", () => {
  rawDrafts[rawMode()] = rawContextTextarea.value;
  storeRawDrafts();
  markRawDraft();
});

async function openContextModal(defaultTab = "user-profile") {
  if (!contextModal) return;
  contextModal.style.display = "flex";

  switchContextTab(defaultTab);

  try {
    const data = await invokeTauri("get_personal_context");
    if (data) {
      cachedContext = data;
      renderFactsList(userFactsList, data.user_facts, "user");
      renderFactsList(memoryFactsList, data.memory_facts, "memory");

      fillRawEditor();
      if (soulDirectivesContent) {
        soulDirectivesContent.textContent = data.soul_directives || "";
      }
      refreshContextBadge();
    }
  } catch (err) {
    console.error("Error loading personal context:", err);
  }
}

function closeContextModal() {
  if (contextModal) {
    contextModal.style.display = "none";
  }
}

function switchContextTab(tabName) {
  document.querySelectorAll(".context-tab").forEach(tab => {
    tab.classList.toggle("active", tab.dataset.tab === tabName);
  });
  document.querySelectorAll(".context-tab-pane").forEach(pane => {
    pane.style.display = pane.id === `pane-${tabName}` ? "flex" : "none";
  });

  if (tabName === "raw-editor") fillRawEditor();
}

async function handleMyContextCommand() {
  chatInput.value = "";

  appendMessage("user", "/mycontext");

  let factsCount = 0;
  let memCount = 0;
  try {
    const data = await invokeTauri("get_personal_context");
    if (data) {
      cachedContext = data;
      factsCount = data.user_facts?.length || 0;
      memCount = data.memory_facts?.length || 0;
    }
  } catch (e) {
    console.warn("Could not pre-fetch context stats:", e);
  }

  const msgDiv = document.createElement("div");
  msgDiv.className = "message assistant";
  msgDiv.innerHTML = `
    <div class="message-sender">Toby Bot</div>
    <div class="message-content">
      <div class="inline-context-card">
        <div class="inline-context-stats">
          <strong>${factsCount}</strong> facts about you · <strong>${memCount}</strong> rules
        </div>
        <button type="button" class="inline-open-btn" id="inspect-context-trigger-btn">Open</button>
      </div>
    </div>
  `;
  chatContainer.appendChild(msgDiv);
  chatContainer.scrollTop = chatContainer.scrollHeight;

  const triggerBtn = msgDiv.querySelector("#inspect-context-trigger-btn");
  if (triggerBtn) {
    triggerBtn.addEventListener("click", () => {
      openContextModal();
    });
  }

  // Open the interactive inspector modal immediately
  openContextModal();
}

function initContextEventListeners() {
  if (openContextBtn) {
    openContextBtn.addEventListener("click", () => openContextModal());
  }

  if (contextModalCloseBtn) {
    contextModalCloseBtn.addEventListener("click", closeContextModal);
  }

  if (contextModalDoneBtn) {
    contextModalDoneBtn.addEventListener("click", closeContextModal);
  }

  if (contextModal) {
    contextModal.addEventListener("click", (e) => {
      if (e.target === contextModal) {
        closeContextModal();
      }
    });
  }

  window.addEventListener("keydown", (e) => {
    if (e.key === "Escape" && contextModal && contextModal.style.display === "flex") {
      closeContextModal();
    }
  });

  document.querySelectorAll(".context-tab").forEach(tab => {
    tab.addEventListener("click", () => {
      switchContextTab(tab.dataset.tab);
    });
  });

  async function handleAddUserFact() {
    if (!newUserFactInput) return;
    const val = newUserFactInput.value.trim();
    if (!val) return;
    try {
      const updated = await invokeTauri("add_personal_fact", { fact: val, target: "user" });
      newUserFactInput.value = "";
      if (cachedContext) cachedContext.user_facts = updated;
      renderFactsList(userFactsList, updated, "user");
      refreshContextBadge();
    } catch (e) {
      alert("Error adding fact: " + e);
    }
  }

  if (addUserFactBtn) addUserFactBtn.addEventListener("click", handleAddUserFact);
  if (newUserFactInput) {
    newUserFactInput.addEventListener("keydown", (e) => {
      if (e.key === "Enter") {
        e.preventDefault();
        handleAddUserFact();
      }
    });
  }

  async function handleAddMemoryFact() {
    if (!newMemoryFactInput) return;
    const val = newMemoryFactInput.value.trim();
    if (!val) return;
    try {
      const updated = await invokeTauri("add_personal_fact", { fact: val, target: "memory" });
      newMemoryFactInput.value = "";
      if (cachedContext) cachedContext.memory_facts = updated;
      renderFactsList(memoryFactsList, updated, "memory");
      refreshContextBadge();
    } catch (e) {
      alert("Error adding memory: " + e);
    }
  }

  if (addMemoryFactBtn) addMemoryFactBtn.addEventListener("click", handleAddMemoryFact);
  if (newMemoryFactInput) {
    newMemoryFactInput.addEventListener("keydown", (e) => {
      if (e.key === "Enter") {
        e.preventDefault();
        handleAddMemoryFact();
      }
    });
  }

  if (rawEditorSelect) {
    rawEditorSelect.addEventListener("change", fillRawEditor);
  }

  if (saveRawContextBtn) {
    saveRawContextBtn.addEventListener("click", async () => {
      const isMemory = rawEditorSelect && rawEditorSelect.value === "memory";
      const newText = rawContextTextarea.value;
      try {
        // Only the edited file is sent, so the other one is never overwritten with a stale copy.
        if (!isMemory) {
          await invokeTauri("save_personal_context", { userProfile: newText, agentMemory: null });
          if (cachedContext) cachedContext.user_profile = newText;
        } else {
          await invokeTauri("save_personal_context", { userProfile: null, agentMemory: newText });
          if (cachedContext) cachedContext.agent_memory = newText;
        }
        delete rawDrafts[isMemory ? "memory" : "user"];
        storeRawDrafts();
        saveRawContextBtn.textContent = "Saved ✓";
        setTimeout(() => {
          markRawDraft();
        }, 1800);
        refreshContextBadge();
      } catch (err) {
        alert("Failed to save: " + err);
      }
    });
  }

  if (toastCloseBtn) {
    toastCloseBtn.addEventListener("click", () => {
      if (learningToast) learningToast.style.display = "none";
    });
  }

  if (window.__TAURI__ && window.__TAURI__.event) {
    window.__TAURI__.event.listen("context-learned", (e) => {
      const fact = e.payload?.fact;
      const target = e.payload?.target || "memory";
      if (fact) {
        showLearningToast(fact, target, e.payload?.category || "");
        if (target === "coding") renderCodingRules();
        refreshContextBadge();
        if (contextModal && contextModal.style.display === "flex") {
          openContextModal();
        }
      }
    });

    window.__TAURI__.event.listen("context-updated", () => {
      refreshContextBadge();
    });

    window.__TAURI__.event.listen("tool-call-proposed", (e) => {
      if (e.payload) {
        renderDispatchApprovalCard(e.payload);
      }
    });

    window.__TAURI__.event.listen("cron-job-completed", (e) => {
      if (e.payload) {
        showToastNotification(`Scheduled Job "${e.payload.name}" executed!`);
        renderCronView();
      }
    });
  }
}

// -------------------------------------------------------------
// Cron & Scheduled Jobs Management
// -------------------------------------------------------------
async function renderCronView() {
  try {
    const config = await invokeTauri("get_cron_config");
    const webhookInput = document.getElementById("discord-webhook-input");
    if (webhookInput && config && config.discord_webhook_url) {
      webhookInput.value = config.discord_webhook_url;
    }

    const sidebarBadge = document.getElementById("sidebar-cron-count");
    if (sidebarBadge && config && config.jobs) {
      sidebarBadge.textContent = config.jobs.length;
    }

    const grid = document.getElementById("cron-jobs-grid");
    if (!grid) return;

    if (!config || !config.jobs || config.jobs.length === 0) {
      if (sidebarBadge) sidebarBadge.textContent = "0";
      grid.innerHTML = '<div class="empty-facts-notice">No jobs yet.</div>';
      return;
    }

    const openOutputs = new Set(Array.from(grid.querySelectorAll("details[open]"), (d) => d.dataset.id));
    grid.innerHTML = "";
    config.jobs.forEach(job => {
      const card = document.createElement("div");
      card.className = "cron-job-card";
      card.innerHTML = `
        <div class="cron-job-header">
          <span class="cron-job-title"><span class="status-dot${job.enabled ? ' on' : ''}"></span>${escapeHtml(job.name)}</span>
          <div class="cron-job-actions">
            <button type="button" class="btn-session-load run-job-btn" data-id="${escapeHtml(job.id)}">Run</button>
            <button type="button" class="toggle-job-btn" data-id="${escapeHtml(job.id)}" data-enabled="${job.enabled}">
              ${job.enabled ? 'Pause' : 'Resume'}
            </button>
            <button type="button" class="btn-session-del del-job-btn" data-id="${escapeHtml(job.id)}">Delete</button>
          </div>
        </div>
        <div class="cron-job-prompt">${escapeHtml(job.prompt)}</div>
        <div class="cron-job-meta">
          <span class="kind-tag">${job.kind === "reminder" ? "Reminder" : "Toby Bot"}</span>
          <span>${escapeHtml(describeCronTiming(job))}</span>
          ${[job.deliver_desktop !== false && "Desktop", job.deliver_discord && "Discord", job.speak && "Speak"].filter(Boolean).map((d) => `<span>${d}</span>`).join("")}
          <span>Last run ${escapeHtml(job.last_run ? job.last_run.slice(0, 16) : 'never')}</span>
        </div>
        ${job.last_output ? `
          <details class="cron-output" data-id="${escapeHtml(job.id)}" ${openOutputs.has(job.id) ? "open" : ""}>
            <summary>Last output</summary>
            <div>${escapeHtml(job.last_output)}</div>
          </details>
        ` : ''}
      `;
      grid.appendChild(card);
    });

    grid.querySelectorAll(".run-job-btn").forEach(btn => {
      btn.addEventListener("click", async () => {
        btn.textContent = "Running…";
        try {
          const out = await invokeTauri("run_cron_job_now", { id: btn.dataset.id });
          showToastNotification("Job completed!");
          renderCronView();
        } catch (e) {
          alert("Job run error: " + e);
          btn.textContent = "Run";
        }
      });
    });

    grid.querySelectorAll(".toggle-job-btn").forEach(btn => {
      btn.addEventListener("click", async () => {
        const id = btn.dataset.id;
        const nowEnabled = btn.dataset.enabled === "true";
        await invokeTauri("toggle_cron_job", { id, enabled: !nowEnabled });
        renderCronView();
      });
    });

    grid.querySelectorAll(".del-job-btn").forEach(btn => {
      btn.addEventListener("click", async () => {
        await invokeTauri("delete_cron_job", { id: btn.dataset.id });
        renderCronView();
      });
    });

  } catch (e) {
    console.error("Cron view error:", e);
  }
}

function initCronEventListeners() {
  const saveWebhookBtn = document.getElementById("save-webhook-btn");
  const testWebhookBtn = document.getElementById("test-webhook-btn");
  const webhookInput = document.getElementById("discord-webhook-input");
  const webhookStatus = document.getElementById("webhook-status-msg");
  const newCronForm = document.getElementById("new-cron-form");

  if (saveWebhookBtn && webhookInput) {
    saveWebhookBtn.addEventListener("click", async () => {
      try {
        await invokeTauri("set_discord_webhook", { url: webhookInput.value.trim() || null });
        if (webhookStatus) {
          webhookStatus.textContent = "Saved";
          webhookStatus.style.color = "var(--accent)";
        }
        showToastNotification("Webhook saved");
      } catch (err) {
        if (webhookStatus) {
          webhookStatus.textContent = "Error saving: " + err;
          webhookStatus.style.color = "var(--danger)";
        }
      }
    });
  }

  if (testWebhookBtn && webhookInput) {
    testWebhookBtn.addEventListener("click", async () => {
      const url = webhookInput.value.trim();
      if (!url) {
        alert("Please enter a Discord Webhook URL first.");
        return;
      }
      testWebhookBtn.textContent = "Sending...";
      try {
        const res = await invokeTauri("test_discord_webhook", { webhookUrl: url });
        showToastNotification(res || "Discord test sent!");
        testWebhookBtn.textContent = "Test Notification";
      } catch (err) {
        alert("Failed to send Discord test: " + err);
        testWebhookBtn.textContent = "Test Notification";
      }
    });
  }

  if (newCronForm) {
    let cronKind = "reminder";
    const whenSelect = document.getElementById("cron-when-select");
    const atInput = document.getElementById("cron-at-input");
    const intervalInput = document.getElementById("cron-interval-input");
    const atLabel = document.getElementById("cron-at-label");
    const promptLabel = document.getElementById("cron-prompt-label");
    const promptInput = document.getElementById("cron-prompt-input");

    document.querySelectorAll("#cron-kind-group [data-kind]").forEach((btn) => {
      btn.addEventListener("click", () => {
        cronKind = btn.dataset.kind;
        document.querySelectorAll("#cron-kind-group [data-kind]").forEach((b) => b.classList.toggle("active", b === btn));
        promptLabel.textContent = cronKind === "reminder" ? "Message" : "Ask Toby Bot";
        promptInput.placeholder = cronKind === "reminder" ? "Stand up and stretch" : "Summarise git status across my projects";
      });
    });

    const syncWhen = () => {
      const every = whenSelect.value === "every";
      atInput.hidden = every;
      atInput.required = !every;
      intervalInput.hidden = !every;
      atLabel.textContent = every ? "Minutes" : "Time";
    };
    whenSelect.addEventListener("change", syncWhen);
    syncWhen();

    newCronForm.addEventListener("submit", async (e) => {
      e.preventDefault();
      const name = document.getElementById("cron-name-input").value.trim();
      const prompt = promptInput.value.trim();
      if (!name || !prompt) return;
      try {
        await invokeTauri("add_cron_job", {
          name,
          prompt,
          intervalMinutes: parseInt(intervalInput.value, 10) || 60,
          deliverDiscord: document.getElementById("cron-discord-toggle").checked,
          kind: cronKind,
          when: whenSelect.value,
          at: atInput.value || null,
          deliverDesktop: document.getElementById("cron-desktop-toggle").checked,
          speak: document.getElementById("cron-speak-toggle").checked,
        });
        newCronForm.reset();
        syncWhen();
        showToastNotification(`"${name}" scheduled`);
        renderCronView();
      } catch (err) {
        showToastNotification(`Couldn't schedule: ${err}`);
      }
    });
  }

  const presets = {
    "preset-briefing-btn": {
      name: "Morning briefing", kind: "prompt", when: "daily", at: "08:30", speak: true,
      prompt: "Morning briefing. Use the tasks tool to list open tasks, schedule to list reminders, dispatch_status for agent results, and system_status. Then give me the top 3 things for today with the smallest first step for each, and anything due. Mention the PC or agents only if something looks wrong. Under 120 words, no preamble.",
    },
    "preset-wrapup-btn": {
      name: "Evening wrap-up", kind: "prompt", when: "daily", at: "18:00", speak: false,
      prompt: "Evening wrap-up. Use the tasks tool to see what got done today and what's still open. Celebrate what's done in one line, then suggest the single first thing to start tomorrow. Under 80 words.",
    },
    "preset-break-btn": {
      name: "Break", kind: "reminder", when: "every", interval: 60, speak: true,
      prompt: "Stand up, drink some water, look away from the screen for a minute.",
    },
  };
  Object.entries(presets).forEach(([id, p]) => {
    document.getElementById(id)?.addEventListener("click", async () => {
      const prefsNow = await invokeTauri("get_settings").catch(() => null);
      const discordReady = !!(prefsNow && prefsNow.discord && prefsNow.discord.enabled && prefsNow.discord.owner_id);
      try {
        await invokeTauri("add_cron_job", {
          name: p.name, prompt: p.prompt, intervalMinutes: p.interval || 60, deliverDiscord: discordReady,
          kind: p.kind, when: p.when, at: p.at || null, deliverDesktop: true, speak: p.speak,
        });
        showToastNotification(`${p.name} added${p.at ? ` (${p.at})` : ""}`);
        renderCronView();
      } catch (err) {
        showToastNotification(`Couldn't add: ${err}`);
      }
    });
  });
}

function describeCronTiming(job) {
  if (job.run_at) return `Once · ${job.run_at.slice(0, 16)}`;
  if (job.daily_at) return `Daily · ${job.daily_at}`;
  return `Every ${Number(job.interval_minutes)} min`;
}

// -------------------------------------------------------------
// Project Intake Pipeline Wizard
// -------------------------------------------------------------
function initIntakeWizard() {
  const form = document.getElementById("intake-project-form");
  const termView = document.getElementById("intake-terminal-view");
  const termOut = document.getElementById("intake-terminal-output");
  const statusTitle = document.getElementById("intake-status-title");

  if (!form) return;

  function setActiveStep(num) {
    for (let i = 1; i <= 5; i++) {
      const step = document.getElementById(`step-${i}-badge`);
      if (step) {
        if (i < num) {
          step.className = "intake-step done";
        } else if (i === num) {
          step.className = "intake-step active";
        } else {
          step.className = "intake-step";
        }
      }
    }
  }

  form.addEventListener("submit", async (e) => {
    e.preventDefault();
    const name = document.getElementById("intake-name-input").value.trim();
    const engine = document.getElementById("intake-dispatch-engine").value;
    const desc = document.getElementById("intake-desc-input").value.trim();

    if (!name || !desc) return;

    termView.style.display = "flex";
    termOut.textContent = `=== HERMES PROJECT INTAKE PIPELINE: ${name.toUpperCase()} ===\n`;
    const engineLabel = engine.includes("claude") ? "Claude Code" : "Antigravity";
    // One folder name, inside ~/Documents (the backend rejects anything outside home).
    const folder = name.replace(/[\/\\]+/g, "-").replace(/^\.+/, "").trim() || "project";
    const targetDir = `~/Documents/${folder}`;
    const fail = (stage, err) => {
      termOut.textContent += `✗ ${stage} failed: ${err}\n`;
      if (statusTitle) statusTitle.textContent = `Pipeline stopped: ${name}`;
      showToastNotification(`Intake for '${name}' stopped at ${stage.toLowerCase()}`);
    };

    // 1. Brainstorm: the plan is passed to the coding agent below.
    setActiveStep(1);
    termOut.textContent += `[STAGE 1/5] Brainstorming architecture & requirements...\n`;
    let plan = "";
    try {
      const bRes = await invokeTauri("ask_ai", {
        messages: [{ role: "user", content: `Brainstorm the architecture, requirements, risks and a short build plan for the project '${name}': ${desc}` }],
        model: currentActiveModel,
        useTools: false,
        turnId: `intake_${Date.now()}`,
        learn: false,
      });
      plan = (bRes?.reply || "").trim();
      termOut.textContent += `✓ Plan drafted (${plan.split(/\s+/).filter(Boolean).length} words).\n\n`;
    } catch (err) {
      termOut.textContent += `Brainstorm skipped (${err}); the agent will plan from the description alone.\n\n`;
    }

    // 2. Research: the plan itself.
    setActiveStep(2);
    termOut.textContent += `[STAGE 2/5] Plan\n${plan ? plan + "\n\n" : "(none)\n\n"}`;

    // 3. Scaffold: register the dispatch with the project rules attached.
    setActiveStep(3);
    termOut.textContent += `[STAGE 3/5] Preparing ${targetDir} with your project rules...\n`;
    let intakeProposal;
    try {
      intakeProposal = await invokeTauri("propose_dispatch", {
        toolName: engine,
        task: `Scaffold and implement the initial repository for ${name}: ${desc}${plan ? `\n\nPlan to follow:\n${plan}` : ""}`,
        directory: targetDir,
      });
      termOut.textContent += `✓ Ready (${(intakeProposal.injected_rules || []).length} rules attached).\n\n`;
    } catch (err) {
      return fail("Scaffold", err);
    }

    // 4. Dispatch and wait for the agent.
    setActiveStep(4);
    termOut.textContent += `[STAGE 4/5] Running ${engineLabel}. This can take a while...\n`;
    let dispRes;
    try {
      dispRes = await invokeTauri("execute_dispatch", { callId: intakeProposal.call_id });
    } catch (err) {
      return fail("Dispatch", err);
    }
    if (!dispRes?.success) {
      return fail("Dispatch", dispRes?.error || "the agent reported a failure");
    }
    termOut.textContent += `✓ ${engineLabel} finished:\n${dispRes.output || "(no summary)"}\n\n`;

    // 5. Verify: report what the agent says it did; details are in the Agents view.
    setActiveStep(5);
    termOut.textContent += `[STAGE 5/5] Done. Review the changes in ${intakeProposal.directory} (Agents view has the diff summary and log).\n`;
    if (statusTitle) statusTitle.textContent = `Pipeline Completed: ${name}`;
    showToastNotification(`Project '${name}' intake finished`);
  });
}

// Setup Initial Welcome message listen button
document.querySelectorAll(".speak-msg-btn").forEach((btn) => {
  btn.addEventListener("click", () => {
    const content = btn.closest(".message").querySelector(".message-content").textContent;
    speak(content);
  });
});

// Header Sessions & New Chat buttons
const newChatBtn = document.getElementById("new-chat-btn");
if (newChatBtn) newChatBtn.addEventListener("click", () => {
  startNewChat();
  switchView("chat");
});

const sessionsPageNewChatBtn = document.getElementById("sessions-page-new-chat-btn");
if (sessionsPageNewChatBtn) sessionsPageNewChatBtn.addEventListener("click", () => {
  startNewChat();
  switchView("chat");
});

const modalNewChatBtn = document.getElementById("modal-new-chat-btn");
if (modalNewChatBtn) {
  modalNewChatBtn.addEventListener("click", () => {
    const modal = document.getElementById("sessions-modal");
    if (modal) modal.style.display = "none";
    startNewChat();
    switchView("chat");
  });
}

const openSessionsBtn = document.getElementById("open-sessions-btn");
if (openSessionsBtn) openSessionsBtn.addEventListener("click", () => switchView("sessions"));

const sessionsModalCloseBtn = document.getElementById("sessions-modal-close-btn");
if (sessionsModalCloseBtn) {
  sessionsModalCloseBtn.addEventListener("click", () => {
    const modal = document.getElementById("sessions-modal");
    if (modal) modal.style.display = "none";
  });
}

// -------------------------------------------------------------
// Dedicated Session History View
// -------------------------------------------------------------
async function renderSessionsView() {
  const grid = document.getElementById("sessions-full-grid");
  if (!grid) return;

  grid.innerHTML = "<div class='empty-facts-notice'>Loading conversation history...</div>";
  try {
    const list = await invokeTauri("list_chat_sessions");
    refreshSessionsBadge();
    if (!list || list.length === 0) {
      grid.innerHTML = "<div class='empty-facts-notice'>No saved conversations yet. Start chatting in Chat & Voice to auto-save!</div>";
      return;
    }

    function renderList(items) {
      grid.innerHTML = "";
      if (items.length === 0) {
        grid.innerHTML = "<div class='empty-facts-notice'>No conversations found.</div>";
        return;
      }
      items.forEach(sess => {
        const card = document.createElement("div");
        card.className = "session-full-card" + (sess.id === currentSessionId ? " active-session" : "");
        const preview = sess.preview || (sess.messages && sess.messages[0] ? sess.messages[0].content : "Conversation session");

        card.innerHTML = `
          <div class="session-full-header">
            <span class="session-full-title">${sess.id === currentSessionId ? '<span class="status-dot on"></span>' : ''}${escapeHtml(sess.title || "Untitled")}</span>
            <div class="session-full-actions">
              <button type="button" class="btn-session-load open-full-sess-btn" data-id="${escapeHtml(sess.id)}">Open</button>
              <button type="button" class="btn-session-del del-full-sess-btn" data-id="${escapeHtml(sess.id)}">Delete</button>
            </div>
          </div>
          <div class="session-full-preview">${escapeHtml(preview.slice(0, 200))}</div>
          <div class="session-full-meta"><span>${Number(sess.message_count || 0)} messages</span><span>${escapeHtml(sess.updated_at || "")}</span></div>
        `;
        grid.appendChild(card);
      });

      grid.querySelectorAll(".open-full-sess-btn").forEach(btn => {
        btn.addEventListener("click", async () => {
          const id = btn.dataset.id;
          try {
            const loaded = await openSession(id);
            if (loaded) {
              showToastNotification(`Loaded "${loaded.title}"`);
              switchView("chat");
            }
          } catch (e) {
            alert("Failed to load session: " + e);
          }
        });
      });

      grid.querySelectorAll(".del-full-sess-btn").forEach(btn => {
        btn.addEventListener("click", async () => {
          if (!confirm("Are you sure you want to delete this conversation?")) return;
          try {
            await deleteSession(btn.dataset.id);
            showToastNotification("Conversation deleted");
            renderSessionsView();
          } catch (e) {
            alert("Failed to delete session: " + e);
          }
        });
      });
    }

    renderList(list);

    const searchInput = document.getElementById("sessions-search-input");
    if (searchInput) {
      searchInput.oninput = (e) => {
        const q = e.target.value.toLowerCase().trim();
        if (!q) {
          renderList(list);
        } else {
          const filtered = list.filter(s =>
            (s.title && s.title.toLowerCase().includes(q)) ||
            (s.preview && s.preview.toLowerCase().includes(q))
          );
          renderList(filtered);
        }
      };
    }
  } catch (err) {
    grid.innerHTML = `<div class='empty-facts-notice'>Error loading sessions: ${err}</div>`;
  }
}

// -------------------------------------------------------------
// Dedicated Personal Context View & Subtabs
// -------------------------------------------------------------
async function renderContextView() {
  await refreshContextBadge();
  if (cachedContext) {
    if (userFactsList) renderFactsList(userFactsList, cachedContext.user_facts || [], "user");
    if (memoryFactsList) renderFactsList(memoryFactsList, cachedContext.memory_facts || [], "memory");
    fillRawEditor();
    if (soulDirectivesContent) {
      soulDirectivesContent.textContent = cachedContext.soul_directives || "Toby Bot Soul Directives loaded.";
    }
  }
}

function initContextPageSubtabs() {
  const subtabs = document.querySelectorAll("#context-page-subtabs .settings-subtab");
  subtabs.forEach((tab) => {
    tab.addEventListener("click", () => {
      const tabName = tab.dataset.contextTab;
      subtabs.forEach((t) => t.classList.remove("active"));
      tab.classList.add("active");

      const panes = document.querySelectorAll(".context-page-pane");
      panes.forEach((p) => (p.style.display = "none"));

      if (tabName === "user-profile") {
        const pane = document.getElementById("pane-page-user-profile");
        if (pane) pane.style.display = "flex";
      } else if (tabName === "agent-memory") {
        const pane = document.getElementById("pane-page-agent-memory");
        if (pane) pane.style.display = "flex";
      } else if (tabName === "raw-editor") {
        const pane = document.getElementById("pane-page-raw-editor");
        if (pane) pane.style.display = "flex";
      } else if (tabName === "soul-directives") {
        const pane = document.getElementById("pane-page-soul-directives");
        if (pane) pane.style.display = "flex";
      } else if (tabName === "coding-rules") {
        const pane = document.getElementById("pane-page-coding-rules");
        if (pane) pane.style.display = "flex";
        renderCodingRules();
      }
    });
  });

  const addBtn = document.getElementById("add-coding-rule-btn");
  const input = document.getElementById("new-coding-rule-input");
  const section = document.getElementById("new-coding-rule-section");
  const add = async () => {
    const rule = input.value.trim();
    if (!rule) return;
    try {
      const added = await invokeTauri("coding_rule_add", { section: section.value, rule });
      input.value = "";
      if (!added) showToastNotification("A rule like that already exists.");
      renderCodingRules();
    } catch (e) {
      showToastNotification(String(e));
    }
  };
  addBtn?.addEventListener("click", add);
  input?.addEventListener("keydown", (e) => e.key === "Enter" && add());
  window.__TAURI__?.event?.listen("coding-rules-updated", () => renderCodingRules());
  renderCodingRules();
}

async function renderCodingRules() {
  const list = document.getElementById("coding-rules-list");
  const count = document.getElementById("coding-rules-tab-count");
  const stats = document.getElementById("coding-stats");
  if (!list) return;
  const data = await invokeTauri("coding_rules").catch(() => null);
  if (!data) return;
  const total = data.sections.reduce((n, s) => n + s.rules.length, 0);
  if (count) count.textContent = total;
  const st = data.stats;
  const reviewed = st.accepted + st.rejected;
  if (stats) {
    stats.textContent = reviewed
      ? `${st.accepted} of ${reviewed} proposed changes accepted (${Math.round((100 * st.accepted) / reviewed)}%) · ${st.rejected} rejected · ${st.rewritten} rewritten · ${st.reverted} reverted`
      : "No feedback yet. Review changes in the Code view, or deny or revert edits in chat, and Toby Bot will learn from it.";
  }
  list.innerHTML = "";
  if (!total) {
    list.innerHTML = `<div class="empty-facts-notice">No coding rules yet.</div>`;
    return;
  }
  data.sections.forEach((sec) => {
    if (!sec.rules.length) return;
    const head = document.createElement("div");
    head.className = "coding-section-head";
    head.textContent = sec.section === "general" ? "All languages" : sec.section;
    list.appendChild(head);
    sec.rules.forEach((rule) => {
      const card = document.createElement("div");
      card.className = "fact-card";
      card.innerHTML = `<div class="fact-content-wrap"><span class="fact-bullet">•</span><span class="fact-text"></span></div><button class="fact-delete-btn" title="Delete this rule">✕</button>`;
      card.querySelector(".fact-text").textContent = rule;
      card.querySelector(".fact-delete-btn").addEventListener("click", async () => {
        await invokeTauri("coding_rule_remove", { section: sec.section, rule }).catch((e) => showToastNotification(String(e)));
        renderCodingRules();
      });
      list.appendChild(card);
    });
  });
}

// -------------------------------------------------------------
// Quick Command Palette Modal (Ctrl+K)
// -------------------------------------------------------------
function initCommandPalette() {
  const modal = document.getElementById("cmd-palette-modal");
  const input = document.getElementById("cmd-palette-input");
  const resultsContainer = document.getElementById("cmd-palette-results");
  const headerBtn = document.getElementById("header-cmd-btn");
  const sidebarBtn = document.getElementById("sidebar-quick-cmd-btn");

  const commands = [
    { id: "chat", title: "Chat", sub: "Flagship conversation, Kokoro TTS, faster-whisper STT", category: "Workspaces", icon: "💬", kbd: "Alt+1", run: () => switchView("chat") },
    { id: "terminal", title: "Terminal", sub: "Interactive bash session with quick actions", category: "Workspaces", icon: "💻", kbd: "Alt+2", run: () => switchView("terminal") },
    { id: "split", title: "Split view", sub: "Side-by-side Chat and Terminal for multitasking", category: "Workspaces", icon: "🔲", kbd: "Alt+3", run: () => switchView("split") },
    { id: "code", title: "Code", sub: "Editor with an assistant that fixes code through changes you review", category: "Workspaces", icon: "", kbd: "Alt+E", run: () => switchView("code") },
    { id: "intake", title: "Intake", sub: "5-stage autonomous orchestrator: Brainstorm → Verify", category: "Workspaces", icon: "🚀", kbd: "Alt+4", run: () => switchView("intake") },
    { id: "dispatch", title: "Agents", sub: "Claude Code & Antigravity task delegation with rule injection", category: "Workspaces", icon: "⚡", kbd: "Alt+5", run: () => switchView("dispatch") },
    { id: "cron", title: "Schedules", sub: "Background cron automation & webhook alerts", category: "Workspaces", icon: "⏱️", kbd: "Alt+6", run: () => switchView("cron") },
    { id: "context", title: "Memory", sub: "USER.md profile, MEMORY.md rules, and soul directives", category: "Workspaces", icon: "🧠", kbd: "Alt+7", run: () => switchView("context") },
    { id: "models", title: "Models", sub: "Ollama weights, Hugging Face GGUF catalog & RTX 5070 dynamics", category: "Workspaces", icon: "📦", kbd: "Alt+8", run: () => switchView("models") },
    { id: "sessions", title: "History", sub: "View, restore, and manage past chat sessions", category: "Workspaces", icon: "🗂️", kbd: "Alt+9", run: () => switchView("sessions") },
    { id: "tasks", title: "Tasks", sub: "To-do list", category: "Workspaces", icon: "", kbd: "Alt+0", run: () => switchView("tasks") },
    { id: "settings", title: "Settings", sub: "Tools, Discord, library, background", category: "Workspaces", icon: "", run: () => switchView("settings") },
    { id: "discord", title: "Discord", sub: "Connect, pair, notifications", category: "Workspaces", icon: "", run: () => { switchView("settings"); showPrefsPane("discord"); } },
    { id: "capture", title: "Quick capture", sub: "Jot a task, reminder or note", category: "Actions", icon: "", run: () => invokeTauri("open_capture_window") },
    { id: "focus", title: "Start 25 min focus", sub: "Focus timer with check-ins", category: "Actions", icon: "", run: () => invokeTauri("focus_start", { task: "Focus block", minutes: 25, checkinMinutes: 10 }) },
    { id: "undo", title: "Undo last exchange", sub: "Remove the last question and answer", category: "Actions", icon: "", run: () => undoLastTurn() },
    { id: "new-chat", title: "New chat", sub: "Clear context and start a clean session", category: "Actions", icon: "✨", run: () => { startNewChat(); switchView("chat"); } },
    { id: "incognito", title: "Toggle incognito", sub: "Air-gapped volatile RAM buffer with zero disk/network egress", category: "Actions", icon: "🔒", run: () => toggleIncognitoMode() },
    { id: "burn", title: "Burn incognito session", sub: "Immediately scrub volatile memory and wipe conversation", category: "Actions", icon: "🔥", run: () => burnIncognitoSession(true) },
    { id: "clear-term", title: "Clear terminal", sub: "Wipe terminal scrollback buffer", category: "Actions", icon: "🧹", run: () => { document.getElementById("term-clear-btn")?.click(); switchView("terminal"); } },
    { id: "restart-shell", title: "Restart shell", sub: "Respawn interactive bash PTY process", category: "Actions", icon: "🔄", run: () => { document.getElementById("term-restart-btn")?.click(); switchView("terminal"); } },
    { id: "refresh-models", title: "Refresh models", sub: "Reload installed local models from daemon", category: "Actions", icon: "🔄", run: () => loadModels() }
  ];

  let selectedIndex = 0;
  let currentFiltered = [...commands];

  function openPalette() {
    if (!modal || !input) return;
    modal.style.display = "flex";
    input.value = "";
    selectedIndex = 0;
    renderResults(commands);
    setTimeout(() => input.focus(), 40);
  }

  function closePalette() {
    if (modal) modal.style.display = "none";
  }

  function renderResults(items) {
    currentFiltered = items;
    if (!resultsContainer) return;
    resultsContainer.innerHTML = "";

    if (items.length === 0) {
      resultsContainer.innerHTML = "<div class='empty-facts-notice' style='padding: 20px;'>No matching tools or actions found.</div>";
      return;
    }

    let lastCategory = null;
    items.forEach((item, index) => {
      if (item.category !== lastCategory) {
        lastCategory = item.category;
        const catHeader = document.createElement("div");
        catHeader.className = "cmd-category-header";
        catHeader.textContent = item.category;
        resultsContainer.appendChild(catHeader);
      }

      const el = document.createElement("div");
      el.className = "cmd-item" + (index === selectedIndex ? " selected" : "");
      el.innerHTML = `
        <div class="cmd-item-info">
          <span class="cmd-item-title">${escapeHtml(item.title)}</span>
        </div>
        ${item.kbd ? `<kbd class="cmd-item-kbd">${escapeHtml(item.kbd)}</kbd>` : ''}
      `;
      el.addEventListener("click", () => {
        closePalette();
        item.run();
      });
      resultsContainer.appendChild(el);
    });

    const selectedEl = resultsContainer.querySelector(".cmd-item.selected");
    if (selectedEl) selectedEl.scrollIntoView({ block: "nearest" });
  }

  if (headerBtn) headerBtn.addEventListener("click", openPalette);
  if (sidebarBtn) sidebarBtn.addEventListener("click", openPalette);

  if (modal) {
    modal.addEventListener("click", (e) => {
      if (e.target === modal) closePalette();
    });
  }

  if (input) {
    input.addEventListener("input", (e) => {
      const q = e.target.value.toLowerCase().trim();
      selectedIndex = 0;
      if (!q) {
        renderResults(commands);
      } else {
        const filtered = commands.filter(c =>
          c.title.toLowerCase().includes(q) ||
          c.sub.toLowerCase().includes(q) ||
          c.category.toLowerCase().includes(q)
        );
        renderResults(filtered);
      }
    });

    input.addEventListener("keydown", (e) => {
      if (e.key === "Escape") {
        closePalette();
      } else if (e.key === "ArrowDown") {
        e.preventDefault();
        if (currentFiltered.length > 0) {
          selectedIndex = (selectedIndex + 1) % currentFiltered.length;
          renderResults(currentFiltered);
        }
      } else if (e.key === "ArrowUp") {
        e.preventDefault();
        if (currentFiltered.length > 0) {
          selectedIndex = (selectedIndex - 1 + currentFiltered.length) % currentFiltered.length;
          renderResults(currentFiltered);
        }
      } else if (e.key === "Enter") {
        e.preventDefault();
        if (currentFiltered.length > 0 && currentFiltered[selectedIndex]) {
          closePalette();
          currentFiltered[selectedIndex].run();
        }
      }
    });
  }

  // Global keyboard shortcuts (Ctrl+K, Alt+1..9, Alt+B, Esc)
  window.addEventListener("keydown", (e) => {
    // The terminal owns its keys: Ctrl+K kills to end of line, Alt+B moves back a word, etc.
    if (e.target instanceof Element && e.target.closest(".xterm")) return;
    // So does the code editor (Ctrl+K starts its chords).
    if (e.target instanceof Element && e.target.closest(".monaco-editor") && (e.ctrlKey || e.metaKey)) return;
    if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "k") {
      e.preventDefault();
      if (modal && modal.style.display === "flex") {
        closePalette();
      } else {
        openPalette();
      }
      return;
    }

    if (e.key === "Escape") {
      if (modal && modal.style.display === "flex") {
        closePalette();
        return;
      }
      const contextM = document.getElementById("context-modal");
      if (contextM && contextM.style.display === "flex") contextM.style.display = "none";
      const sessM = document.getElementById("sessions-modal");
      if (sessM && sessM.style.display === "flex") sessM.style.display = "none";
      const uninstM = document.getElementById("uninstall-modal");
      if (uninstM && uninstM.style.display === "flex") uninstM.style.display = "none";
    }

    // Alt + Numbers for quick view switching
    if (e.altKey && !e.ctrlKey && !e.metaKey) {
      if (e.key === "1") { e.preventDefault(); switchView("chat"); }
      else if (e.key === "2") { e.preventDefault(); switchView("terminal"); }
      else if (e.key === "3") { e.preventDefault(); switchView("split"); }
      else if (e.key === "4") { e.preventDefault(); switchView("intake"); }
      else if (e.key === "5") { e.preventDefault(); switchView("dispatch"); }
      else if (e.key === "6") { e.preventDefault(); switchView("cron"); }
      else if (e.key === "7") { e.preventDefault(); switchView("context"); }
      else if (e.key === "8") { e.preventDefault(); switchView("models"); }
      else if (e.key === "9") { e.preventDefault(); switchView("sessions"); }
      else if (e.key === "0") { e.preventDefault(); switchView("tasks"); }
      else if (e.key.toLowerCase() === "e") { e.preventDefault(); switchView("code"); }
      else if (e.key.toLowerCase() === "b") {
        e.preventDefault();
        document.getElementById("sidebar-toggle-btn")?.click();
      }
    }
  });
}

// -------------------------------------------------------------
// Voice Recording (Microphone STT)
// -------------------------------------------------------------
micBtn.addEventListener("click", async () => {
  if (!isRecording) {
    try {
      await invokeTauri("start_recording");
      isRecording = true;
      micBtn.classList.add("recording");
      micBtn.title = "Click to stop recording and transcribe";
      recordingBanner.style.display = "flex";
      chatInput.placeholder = "Listening... Speak into your microphone";
    } catch (err) {
      alert("Failed to start recording: " + err);
    }
  } else {
    try {
      micBtn.classList.remove("recording");
      recordingBanner.style.display = "none";
      chatInput.placeholder = "Transcribing your speech...";
      micBtn.disabled = true;

      const transcript = await invokeTauri("stop_recording");
      isRecording = false;
      micBtn.disabled = false;
      micBtn.title = "Click to speak with microphone";

      if (transcript && transcript.trim().length > 0) {
        chatInput.value = transcript.trim();
        chatInput.placeholder = "Message Toby Bot, or type / for commands";
        sendMessage(transcript.trim());
      } else {
        chatInput.placeholder = "No speech detected. Try again or type.";
      }
    } catch (err) {
      isRecording = false;
      micBtn.disabled = false;
      micBtn.classList.remove("recording");
      recordingBanner.style.display = "none";
      chatInput.placeholder = "Message Toby Bot, or type / for commands";
      alert("Transcription error: " + err);
    }
  }
});

// -------------------------------------------------------------
// Undo
// -------------------------------------------------------------
function undoLastTurn() {
  if (isGeneratingAi) return;
  const activeMessages = isIncognito ? volatileIncognitoMessages : messages;
  const lastUser = activeMessages.map((m) => m.role).lastIndexOf("user");
  if (lastUser < 0) {
    showToastNotification("Nothing to undo");
    return;
  }
  activeMessages.splice(lastUser);
  const nodes = Array.from(chatContainer.querySelectorAll(".message"));
  const lastUserNode = nodes.map((n) => n.matches(".user:not(.local)")).lastIndexOf(true);
  if (lastUserNode >= 0) nodes.slice(lastUserNode).forEach((n) => n.remove());
  if (!isIncognito) {
    // An empty chat is never saved, so remove the stored copy instead.
    if (messages.length) saveCurrentSession();
    else invokeTauri("delete_chat_session", { sessionId: currentSessionId }).then(refreshSessionsBadge);
  }
  window.tobyHome?.render();
  showToastNotification("Removed the last exchange");
}

// -------------------------------------------------------------
// Tasks
// -------------------------------------------------------------
function isVisibleView(view) {
  return workspaceViews && workspaceViews.classList.contains(`view-mode-${view}`);
}

async function refreshTasksBadge(list = null) {
  try {
    const tasks = list || (await invokeTauri("tasks_list"));
    const badge = document.getElementById("sidebar-tasks-count");
    if (badge) badge.textContent = tasks.filter((t) => t.status !== "done").length;
  } catch (e) {}
}

function taskRow(t, isChild) {
  const row = document.createElement("div");
  row.className = `task-row${t.status === "done" ? " done" : ""}${isChild ? " sub" : ""}`;
  row.dataset.id = t.id;
  row.innerHTML = `
    <button type="button" class="task-check" title="${t.status === "done" ? "Mark not done" : "Done"}"></button>
    <span class="task-title" title="Double-click to rename">${escapeHtml(t.title)}</span>
    ${t.due ? `<span class="task-due">${escapeHtml(t.due)}</span>` : ""}
    <div class="task-actions">
      ${t.status !== "done" ? `<button type="button" data-act="now">${t.status === "doing" ? "Later" : "Now"}</button>
      <button type="button" data-act="focus">Focus</button>
      <button type="button" data-act="split">Break down</button>` : ""}
      <button type="button" data-act="del" title="Delete">✕</button>
    </div>
  `;
  row.querySelector(".task-check").addEventListener("click", async () => {
    row.classList.add("completing");
    await invokeTauri("task_update", { id: t.id, status: t.status === "done" ? "todo" : "done" });
    setTimeout(renderTasksView, t.status === "done" ? 0 : 180);
  });
  const title = row.querySelector(".task-title");
  title.addEventListener("dblclick", () => {
    title.contentEditable = "true";
    title.focus();
    document.getSelection()?.selectAllChildren(title);
  });
  title.addEventListener("keydown", (e) => {
    if (e.key === "Enter") { e.preventDefault(); title.blur(); }
    if (e.key === "Escape") { title.textContent = t.title; title.blur(); }
  });
  title.addEventListener("blur", async () => {
    if (title.contentEditable !== "true") return;
    title.contentEditable = "false";
    const v = title.textContent.trim();
    if (v && v !== t.title) await invokeTauri("task_update", { id: t.id, title: v });
  });
  row.querySelectorAll("[data-act]").forEach((btn) => {
    btn.addEventListener("click", async () => {
      const act = btn.dataset.act;
      if (act === "del") {
        row.classList.add("leaving");
        await invokeTauri("task_remove", { id: t.id });
        setTimeout(renderTasksView, 140);
      } else if (act === "now") {
        await invokeTauri("task_update", { id: t.id, status: t.status === "doing" ? "todo" : "doing" });
        renderTasksView();
      } else if (act === "focus") {
        await invokeTauri("task_update", { id: t.id, status: "doing" });
        await invokeTauri("focus_start", { task: t.title, minutes: 25, checkinMinutes: 10 });
        renderTasksView();
      } else if (act === "split") {
        switchView("chat");
        sendMessage(`Break the task "${t.title}" (id ${t.id}) into 3 to 6 small, concrete next actions. Add each one as a subtask with the tasks tool (parent_id ${t.id}). Keep each under 10 words, then list them back to me.`);
      }
    });
  });
  return row;
}

async function renderTasksView() {
  let tasks = [];
  try {
    tasks = await invokeTauri("tasks_list");
  } catch (e) {
    return;
  }
  refreshTasksBadge(tasks);
  const groups = { doing: document.getElementById("tasks-now"), todo: document.getElementById("tasks-next"), done: document.getElementById("tasks-done") };
  if (!groups.todo) return;
  Object.values(groups).forEach((g) => (g.innerHTML = ""));
  const byId = new Map(tasks.map((t) => [t.id, t]));
  const children = (id) => tasks.filter((c) => c.parent === id);
  // Subtasks sit under their parent when they share its status (at any depth); otherwise they
  // start a group of their own, as do tasks whose parent no longer exists.
  const addWithChildren = (t, group, depth) => {
    group.appendChild(taskRow(t, depth > 0));
    if (depth > 16) return;
    children(t.id)
      .filter((c) => c.status === t.status)
      .forEach((c) => addWithChildren(c, group, depth + 1));
  };

  tasks
    .filter((t) => !t.parent || !byId.has(t.parent) || byId.get(t.parent).status !== t.status)
    .forEach((t) => addWithChildren(t, groups[t.status] || groups.todo, 0));

  document.getElementById("task-group-now").hidden = groups.doing.children.length === 0;
  document.getElementById("task-group-done").hidden = groups.done.children.length === 0;
  if (groups.todo.children.length === 0) {
    groups.todo.innerHTML = `<div class="empty-facts-notice">${groups.doing.children.length ? "Nothing queued." : "All clear."}</div>`;
  }
}

function initTasksView() {
  const form = document.getElementById("task-add-form");
  const input = document.getElementById("task-add-input");
  form?.addEventListener("submit", async (e) => {
    e.preventDefault();
    const title = input.value.trim();
    if (!title) return;
    input.value = "";
    await invokeTauri("task_add", { title });
    renderTasksView();
  });
  document.getElementById("task-sort-btn")?.addEventListener("click", async () => {
    const text = input.value.trim();
    if (!text) return input.focus();
    input.value = "";
    showToastNotification("Filing it…");
    invokeTauri("quick_capture", { text }).then(renderTasksView).catch((e) => showToastNotification(String(e)));
  });
  document.getElementById("tasks-clear-done-btn")?.addEventListener("click", async () => {
    await invokeTauri("tasks_clear_done");
    renderTasksView();
  });
}

// -------------------------------------------------------------
// Settings (tools, Discord, library, background)
// -------------------------------------------------------------
let prefs = null;

function getPath(obj, path) {
  return path.split(".").reduce((o, k) => (o == null ? o : o[k]), obj);
}

function setPath(obj, path, value) {
  const keys = path.split(".");
  const last = keys.pop();
  const target = keys.reduce((o, k) => (o[k] ??= {}), obj);
  target[last] = value;
}

function showPrefsPane(name) {
  document.querySelectorAll("#prefs-tabs [data-pane]").forEach((b) => b.classList.toggle("active", b.dataset.pane === name));
  document.querySelectorAll(".prefs-pane").forEach((p) => p.classList.toggle("active", p.dataset.pane === name));
  if (name === "discord") renderDiscordPane();
  if (name === "library") renderLibraryStatus();
}

// Applies one change to the current settings. They're re-read first so a change made
// elsewhere since this view loaded (an "Always allow", a model switch from Discord) is kept.
async function updatePrefs(mutate) {
  try {
    const fresh = await invokeTauri("get_settings");
    mutate(fresh);
    prefs = await invokeTauri("save_settings", { new: fresh });
    renderAlwaysAllowed();
  } catch (e) {
    showToastNotification(`Couldn't save: ${e}`);
  }
}

function renderAlwaysAllowed() {
  const box = document.getElementById("always-allowed-chips");
  if (!box || !prefs) return;
  box.innerHTML = "";
  if (!prefs.auto_approve.length) {
    box.innerHTML = '<span class="hint">Nothing yet. Choose "Always allow" on an approval to add it.</span>';
    return;
  }
  prefs.auto_approve.forEach((tool) => {
    const chip = document.createElement("button");
    chip.type = "button";
    chip.className = "rule-chip removable";
    chip.title = "Click to ask again";
    chip.textContent = tool;
    chip.addEventListener("click", () => {
      updatePrefs((p) => (p.auto_approve = p.auto_approve.filter((t) => t !== tool)));
    });
    box.appendChild(chip);
  });
}

async function renderPrefsView() {
  try {
    prefs = await invokeTauri("get_settings");
  } catch (e) {
    return;
  }
  document.querySelectorAll("[data-setting]").forEach((el) => {
    const v = getPath(prefs, el.dataset.setting);
    if (el.type === "checkbox") el.checked = !!v;
    else el.value = v ?? "";
  });
  const tokenInput = document.getElementById("discord-token-input");
  if (tokenInput) tokenInput.value = prefs.discord.token || "";
  const cmd = document.getElementById("capture-command");
  if (cmd && !cmd.value) {
    const run = await invokeTauri("capture_command").catch(() => "");
    // A Lua long string, so quotes in the path need no escaping.
    if (run) cmd.value = `o.bind("SUPER + ALT + T", "Quick capture", [[${run}]])`;
  }
  renderAlwaysAllowed();
  const active = document.querySelector("#prefs-tabs .active")?.dataset.pane;
  if (active === "discord") renderDiscordPane();
  if (active === "library") renderLibraryStatus();
}

function updateDiscordIndicators(status) {
  const state = status?.state || "off";
  const cls = state === "connected" ? "on" : state === "error" ? "err" : state === "connecting" ? "busy" : "";
  ["sidebar-discord-dot", "prefs-discord-dot"].forEach((id) => {
    const dot = document.getElementById(id);
    if (dot) dot.className = `status-dot ${cls}`;
  });
  const line = document.getElementById("discord-status-line");
  const text = document.getElementById("discord-status-text");
  if (line && text) {
    line.querySelector(".status-dot").className = `status-dot ${cls}`;
    text.textContent =
      state === "connected" ? `Connected as ${status.bot_name || "bot"}` :
      state === "connecting" ? "Connecting…" :
      state === "error" ? status.error || "Error" : "Off";
    line.classList.toggle("is-error", state === "error");
  }
}

async function renderDiscordPane() {
  const status = await invokeTauri("discord_status").catch(() => null);
  updateDiscordIndicators(status);
  if (!prefs) prefs = await invokeTauri("get_settings").catch(() => null);
  const paired = !!prefs?.discord?.owner_id;
  const ownerRow = document.getElementById("discord-owner-row");
  if (ownerRow) ownerRow.hidden = !paired;
  const ownerName = document.getElementById("discord-owner-name");
  if (ownerName) ownerName.textContent = prefs?.discord?.owner_name || "you";
  const steps = document.getElementById("discord-steps");
  if (steps) steps.hidden = paired && status?.state === "connected";

  const pairsBox = document.getElementById("discord-pairs");
  if (!pairsBox) return;
  const pairs = paired ? [] : await invokeTauri("discord_pair_requests").catch(() => []);
  pairsBox.innerHTML = "";
  pairs.forEach((p) => {
    const row = document.createElement("div");
    row.className = "pair-card";
    row.innerHTML = `
      <span><strong>${escapeHtml(p.name)}</strong> wants to pair · code <span class="mono">${escapeHtml(p.code)}</span></span>
      <button type="button" class="btn btn-sm btn-primary">Approve</button>
    `;
    row.querySelector("button").addEventListener("click", async () => {
      try {
        await invokeTauri("discord_approve_pair", { userId: p.user_id });
        prefs = await invokeTauri("get_settings");
        showToastNotification("Paired with Discord");
      } catch (e) {
        showToastNotification(`Pairing failed: ${e}`);
      }
      renderDiscordPane();
    });
    pairsBox.appendChild(row);
  });
}

async function renderLibraryStatus() {
  const el = document.getElementById("library-status-text");
  const s = await invokeTauri("library_status").catch(() => null);
  if (el && s) el.textContent = s.indexed ? `${s.files} files · ${s.chunks} chunks indexed` : "Not indexed yet";
}

function initPrefsView() {
  document.querySelectorAll("#prefs-tabs [data-pane]").forEach((btn) => {
    btn.addEventListener("click", () => showPrefsPane(btn.dataset.pane));
  });

  document.querySelectorAll("[data-setting]").forEach((el) => {
    const evt = el.type === "checkbox" || el.tagName === "SELECT" ? "change" : "change";
    el.addEventListener(evt, () => {
      if (!prefs) return;
      let v = el.type === "checkbox" ? el.checked : el.value.trim();
      if (el.dataset.type === "number") {
        v = parseInt(v, 10);
        if (Number.isNaN(v)) return;
      }
      updatePrefs((p) => setPath(p, el.dataset.setting, v));
    });
  });

  document.getElementById("copy-capture-cmd")?.addEventListener("click", async () => {
    const v = document.getElementById("capture-command").value;
    await navigator.clipboard.writeText(v).catch(() => {});
    showToastNotification("Copied");
  });
  document.getElementById("try-capture-btn")?.addEventListener("click", () => invokeTauri("open_capture_window"));
  document.getElementById("quit-app-btn")?.addEventListener("click", () => invokeTauri("quit_app"));

  document.getElementById("discord-connect-btn")?.addEventListener("click", async () => {
    const token = document.getElementById("discord-token-input").value.trim();
    if (!token) {
      showToastNotification("Paste the bot token first");
      return;
    }
    await updatePrefs((p) => {
      p.discord.token = token;
      p.discord.enabled = true;
    });
    // Restarts are serialised in the backend, so this can't leave two bots connected.
    await invokeTauri("discord_connect").catch((e) => showToastNotification(String(e)));
    renderDiscordPane();
  });
  document.getElementById("discord-disconnect-btn")?.addEventListener("click", async () => {
    await invokeTauri("discord_disconnect");
    prefs = await invokeTauri("get_settings");
    renderDiscordPane();
  });
  document.getElementById("discord-invite-btn")?.addEventListener("click", async () => {
    const url = await invokeTauri("discord_invite_url").catch(() => null);
    if (!url) {
      showToastNotification("Connect with a valid token first");
      return;
    }
    await invokeTauri("open_link", { target: url }).catch((e) => showToastNotification(String(e)));
  });
  document.getElementById("discord-portal-link")?.addEventListener("click", (e) => {
    e.preventDefault();
    invokeTauri("open_link", { target: "https://discord.com/developers/applications" });
  });
  document.getElementById("discord-test-btn")?.addEventListener("click", async () => {
    try {
      await invokeTauri("discord_test");
      showToastNotification("Sent. Check Discord.");
    } catch (e) {
      showToastNotification(`Couldn't send: ${e}`);
    }
  });
  document.getElementById("discord-unpair-btn")?.addEventListener("click", async () => {
    if (!confirm("Unpair this Discord account? The bot will stop answering it.")) return;
    await invokeTauri("discord_unpair");
    prefs = await invokeTauri("get_settings");
    renderDiscordPane();
  });

  document.getElementById("library-open-btn")?.addEventListener("click", () => invokeTauri("open_link", { target: "library" }));
  document.getElementById("library-reindex-btn")?.addEventListener("click", async (e) => {
    const btn = e.currentTarget;
    btn.disabled = true;
    btn.textContent = "Indexing…";
    try {
      const s = await invokeTauri("library_reindex");
      showToastNotification(`Indexed ${s.files} files`);
    } catch (err) {
      showToastNotification(String(err));
    }
    btn.disabled = false;
    btn.textContent = "Index now";
    renderLibraryStatus();
  });
}

// -------------------------------------------------------------
// Focus timer
// -------------------------------------------------------------
let focusState = null;
let focusTicker = null;

function renderFocus() {
  const pill = document.getElementById("focus-pill");
  if (!pill) return;
  if (!focusState) {
    pill.hidden = true;
    clearInterval(focusTicker);
    focusTicker = null;
    return;
  }
  pill.hidden = false;
  const left = Math.max(0, focusState.ends_at - Math.floor(Date.now() / 1000));
  const total = Math.max(1, focusState.ends_at - focusState.started_at);
  document.getElementById("focus-time").textContent = `${Math.floor(left / 60)}:${String(left % 60).padStart(2, "0")}`;
  document.getElementById("focus-task").textContent = focusState.task;
  pill.style.setProperty("--progress", `${(1 - left / total) * 360}deg`);
  if (!focusTicker) focusTicker = setInterval(renderFocus, 1000);
}

function initFocus() {
  document.getElementById("focus-stop-btn")?.addEventListener("click", () => invokeTauri("focus_stop"));
  invokeTauri("focus_status").then((s) => {
    focusState = s;
    renderFocus();
  }).catch(() => {});
}

// -------------------------------------------------------------
// Dispatch jobs (Agents view)
// -------------------------------------------------------------
let jobsRenderTimer = null;
const closedJobLogs = new Set();

function scheduleJobsRender() {
  clearTimeout(jobsRenderTimer);
  jobsRenderTimer = setTimeout(renderDispatchJobs, 120);
}

async function renderDispatchJobs() {
  const jobs = await invokeTauri("dispatch_jobs").catch(() => []);
  const running = jobs.filter((j) => j.status === "running").length;
  const badge = document.getElementById("sidebar-dispatch-count");
  if (badge) badge.textContent = running;
  const list = document.getElementById("dispatch-jobs-list");
  if (!list) return;
  const openIds = new Set(Array.from(list.querySelectorAll("details[open]")).map((d) => d.dataset.id));
  list.innerHTML = jobs.length ? "" : '<div class="empty-facts-notice">Nothing yet.</div>';
  for (const j of jobs) {
    const card = document.createElement("div");
    card.className = `job-card status-${j.status}`;
    const engine = j.engine.includes("anti") ? "Antigravity" : "Claude Code";
    const dir = j.directory.replace(/^\/home\/[^/]+/, "~");
    card.innerHTML = `
      <div class="job-head">
        <span class="status-dot ${j.status === "running" ? "busy" : j.status === "done" ? "on" : "err"}"></span>
        <span class="job-title">${escapeHtml(j.task)}</span>
        ${j.status === "running" ? '<button type="button" class="btn btn-sm btn-ghost job-cancel">Stop</button>' : ""}
      </div>
      <div class="job-meta"><span>${engine}</span><span class="mono">${escapeHtml(dir)}</span><span>${escapeHtml(j.started_at.slice(11, 16))}</span><span>${escapeHtml(j.status)}</span></div>
      ${j.result ? `<div class="job-result">${escapeHtml(j.result.slice(0, 600))}</div>` : ""}
      ${j.diffstat ? `<pre class="job-diff">${escapeHtml(j.diffstat)}</pre>` : ""}
      <details class="job-log" data-id="${escapeHtml(j.id)}"><summary>Log</summary><pre></pre></details>
    `;
    const details = card.querySelector("details");
    const pre = details.querySelector("pre");
    const loadLog = async () => {
      const lines = await invokeTauri("dispatch_job_log", { id: j.id }).catch(() => []);
      pre.textContent = lines.length ? lines.join("\n") : "No log (finished before this session).";
      pre.scrollTop = pre.scrollHeight;
    };
    details.addEventListener("toggle", () => {
      if (details.open) {
        closedJobLogs.delete(j.id);
        loadLog();
      } else {
        closedJobLogs.add(j.id);
      }
    });
    // A running job's log starts open, unless it was closed by hand.
    if (openIds.has(j.id) || (j.status === "running" && !closedJobLogs.has(j.id))) {
      details.open = true;
      loadLog();
    }
    card.querySelector(".job-cancel")?.addEventListener("click", () => invokeTauri("cancel_dispatch_job", { id: j.id }));
    list.appendChild(card);
  }
}

// -------------------------------------------------------------
// Backend events (notices, Discord, tasks, schedules, jobs, focus)
// -------------------------------------------------------------
function initAgentEvents() {
  const ev = window.__TAURI__?.event;
  if (!ev) return;
  ev.listen("hermes-notice", (e) => {
    const { title, body } = e.payload || {};
    const short = String(body || "").replace(/\s+/g, " ").slice(0, 140);
    showToastNotification(short ? `${title}: ${short}` : title);
  });
  ev.listen("tasks-updated", () => (isVisibleView("tasks") ? renderTasksView() : refreshTasksBadge()));
  ev.listen("cron-updated", () => renderCronView());
  ev.listen("discord-status", (e) => {
    updateDiscordIndicators(e.payload);
    if (isVisibleView("settings")) renderDiscordPane();
  });
  ev.listen("discord-pair-request", (e) => {
    showToastNotification(`Discord: ${e.payload?.name} wants to pair. Approve in Settings > Discord.`);
    if (isVisibleView("settings")) renderDiscordPane();
  });
  ev.listen("discord-activity", () => {
    refreshSessionsBadge();
    if (isVisibleView("sessions")) renderSessionsView();
  });
  ev.listen("model-changed", (e) => {
    if (e.payload && e.payload !== currentActiveModel) {
      lastSyncedModel = e.payload;
      localStorage.setItem("hermes_selected_model", e.payload);
      currentActiveModel = e.payload;
      renderModelSelector();
    }
  });
  ev.listen("dispatch-update", scheduleJobsRender);
  ev.listen("dispatch-log", (e) => {
    const pre = document.querySelector(`#dispatch-jobs-list details[data-id="${CSS.escape(e.payload?.id || "")}"][open] pre`);
    if (pre) {
      const atBottom = pre.scrollHeight - pre.scrollTop - pre.clientHeight < 30;
      pre.textContent += (pre.textContent ? "\n" : "") + e.payload.line;
      if (atBottom) pre.scrollTop = pre.scrollHeight;
    }
  });
  ev.listen("focus-update", (e) => {
    focusState = e.payload || null;
    renderFocus();
  });
  ev.listen("focus-ended", () => {
    focusState = null;
    renderFocus();
    if (isVisibleView("tasks")) renderTasksView();
  });
  // Commands Toby Bot runs in the visible terminal: make sure it's on screen.
  ev.listen("agent-terminal-run", () => {
    if (isVisibleView("chat")) switchView("split");
  });

  invokeTauri("discord_status").then(updateDiscordIndicators).catch(() => {});
}

function initSttControls() {
  const btn = document.getElementById("stt-download-btn");
  const status = document.getElementById("stt-download-status");
  const refresh = async () => {
    const st = await invokeTauri("stt_status").catch(() => null);
    if (status && st) status.textContent = st.available ? `Using "${st.model}". Other sizes download once.` : "Local speech-to-text isn't installed.";
  };
  btn?.addEventListener("click", async () => {
    btn.disabled = true;
    if (status) status.textContent = "Downloading… (this is the only time speech-to-text goes online)";
    try {
      const msg = await invokeTauri("stt_download_model");
      if (status) status.textContent = msg;
    } catch (e) {
      if (status) status.textContent = String(e);
    }
    btn.disabled = false;
  });
  document.querySelector('[data-setting="stt_model"]')?.addEventListener("change", () => setTimeout(refresh, 300));
  refresh();
}

// Helpers the Code view (ide.js) uses.
window.hermesApp = {
  invokeTauri,
  showToastNotification,
  escapeHtml,
  renderFormattedContent,
  renderToolRow,
  renderToolSummary,
  renderApprovalCard,
  switchView,
  loadModels,
  getModel: () => currentActiveModel || modelSelect.value,
  isIncognito: () => isIncognito,
};

// Initialize on page load
loadModels();
loadVoices();
setupNavigation();
initTerminal();
initContextEventListeners();
initSettingsEventListeners();
initCronEventListeners();
initIntakeWizard();
initDispatchView();
initContextPageSubtabs();
initSessions();
initIncognitoControls();
initCommandPalette();
initAttachments();
initTasksView();
initPrefsView();
initFocus();
initAgentEvents();
initSttControls();
refreshContextBadge();
refreshSessionsBadge();
refreshTasksBadge();
renderDispatchJobs();


