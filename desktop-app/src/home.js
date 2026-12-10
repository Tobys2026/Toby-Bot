// Ollama status (header dot and banner) and the home screen shown in an empty chat.
// Runs after main.js, which exposes the helpers on window.tobyApp.
const { invokeTauri, escapeHtml, switchView, loadModels } = window.tobyApp;

const chat = document.getElementById("chat-container");
const input = document.getElementById("chat-input");
const dot = document.querySelector(".brand-dot");
const banner = document.getElementById("health-banner");

const HEALTH = {
  ok: { title: "Ollama is running", banner: "" },
  offline: {
    title: "Ollama is not running",
    banner:
      'Ollama isn’t running, so only instant commands like “open downloads” work. <button type="button" class="btn btn-sm btn-ghost">Start Ollama</button>',
  },
  nomodel: {
    title: "No model installed",
    banner:
      'No model is installed yet, so only instant commands like “open downloads” work. <button type="button" class="btn btn-sm btn-ghost">Choose a model</button>',
  },
};

let health = null;
let modelCount = null;

async function checkHealth() {
  const status = await invokeTauri("check_ollama_status").catch(() => null);
  const next = !status?.is_online ? "offline" : status.installed_count ? "ok" : "nomodel";
  const count = status?.installed_count ?? 0;
  const modelsChanged = modelCount !== null && count !== modelCount;
  modelCount = count;
  if (next !== health) {
    health = next;
    dot.classList.remove("offline", "nomodel");
    if (next !== "ok") dot.classList.add(next);
    dot.title = HEALTH[next].title;
    banner.classList.toggle("offline", next === "offline");
    banner.innerHTML = HEALTH[next].banner;
    banner.hidden = next === "ok";
    banner
      .querySelector("button")
      ?.addEventListener("click", next === "offline" ? startOllama : () => switchView("models"));
    render();
  }
  if (modelsChanged) loadModels();
}

/** Starts Ollama if needed (the app also does this itself when it opens). */
async function startOllama() {
  const button = banner.querySelector("button");
  if (button) button.disabled = true;
  try {
    await invokeTauri("start_ollama");
  } catch (e) {
    window.tobyApp.showToastNotification(String(e));
  }
  if (button) button.disabled = false;
  await checkHealth();
  loadModels();
}

/** A plain sentence for errors the user can fix, or null to show the original. */
function explainError(err) {
  checkHealth();
  const text = String(err);
  if (text.includes("Could not reach Ollama")) {
    return "I couldn’t reach Ollama, the program that runs the model. Press Start Ollama at the top, then try again.";
  }
  if (/model .* not found/i.test(text)) {
    return "That model isn’t installed. Pick another at the top, or install it under Settings > Models.";
  }
  return null;
}

// --- home screen ---------------------------------------------------------------------

const pad = (n) => String(n).padStart(2, "0");
const day = (d) => `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}`;
const parseTime = (s) => (s ? new Date(s.replace(" ", "T")) : null);

/** When a schedule will next fire, following the rules in cron.rs. */
function nextRun(job, now) {
  const last = parseTime(job.last_run);
  if (job.run_at) return parseTime(job.run_at);
  if (job.daily_at) {
    const [h, m] = job.daily_at.split(":").map(Number);
    const at = new Date(now);
    at.setHours(h, m, 0, 0);
    // A missed run still happens for three hours.
    const missedForGood = now - at >= 3 * 3600e3;
    if (missedForGood || (last && last >= at)) at.setDate(at.getDate() + 1);
    return at;
  }
  return last ? new Date(last.getTime() + Math.max(job.interval_minutes, 1) * 60e3) : now;
}

function whenText(at, now) {
  if (at <= now) return "due now";
  const time = `${pad(at.getHours())}:${pad(at.getMinutes())}`;
  if (day(at) === day(now)) return `today ${time}`;
  if (day(at) === day(new Date(now.getTime() + 86400e3))) return `tomorrow ${time}`;
  return `${at.toLocaleDateString(undefined, { day: "numeric", month: "short" })} ${time}`;
}

function card(view, title, lines, empty) {
  const body = lines.length ? lines.map((l) => `<p>${escapeHtml(l)}</p>`).join("") : `<p class="empty">${empty}</p>`;
  return `<button type="button" class="home-card" data-view="${view}"><h3>${title}</h3>${body}</button>`;
}

const SUGGESTIONS = ["What’s on my task list?", "Remind me to stretch in 30 minutes", "How is this computer doing?"];

let renderId = 0;

async function render() {
  if (chat.querySelector(":scope > :not(.home)")) return;
  const id = ++renderId;
  const [tasks, cron, jobs] = await Promise.all(
    ["tasks_list", "get_cron_config", "dispatch_jobs"].map((c) => invokeTauri(c).catch(() => null)),
  );
  // A newer render, or a message that arrived while loading, wins.
  if (id !== renderId || chat.querySelector(":scope > :not(.home)")) return;

  const now = new Date();
  const open = (tasks || []).filter((t) => t.status !== "done");
  const urgent = (t) => t.status === "doing" || (t.due && t.due.slice(0, 10) <= day(now));
  const top = [...open.filter(urgent), ...open.filter((t) => !urgent(t))].slice(0, 3);
  const upcoming = (cron?.jobs || [])
    .filter((j) => j.enabled)
    .map((j) => ({ job: j, at: nextRun(j, now) }))
    .filter((u) => u.at)
    .sort((a, b) => a.at - b.at)
    .slice(0, 3);
  const running = (jobs || []).filter((j) => j.status === "running").slice(0, 3);

  const home = document.createElement("div");
  home.className = "home";
  home.innerHTML = `
    <h2>What are we working on?</h2>
    <div class="home-grid">
      ${card(
        "tasks",
        "Tasks",
        top.map((t) => t.title),
        "Nothing to do. Add something here.",
      )}
      ${card(
        "cron",
        "Coming up",
        upcoming.map((u) => `${whenText(u.at, now)} · ${u.job.name}`),
        "Nothing scheduled.",
      )}
      ${card(
        "dispatch",
        "Running agents",
        running.map((j) => j.task),
        "No agents running.",
      )}
    </div>
    <div class="home-try">
      ${SUGGESTIONS.map((s) => `<button type="button" class="chip">${s}</button>`).join("")}
    </div>`;
  home.querySelectorAll(".home-card").forEach((el) => el.addEventListener("click", () => switchView(el.dataset.view)));
  // Fill the box rather than send, so the text can be changed first.
  home.querySelectorAll(".chip").forEach((el) =>
    el.addEventListener("click", () => {
      input.value = el.textContent;
      input.focus();
    }),
  );
  chat.replaceChildren(home);
}

window.tobyHome = { render, explainError };

render();
// Check once Ollama has had the chance to start, so no false warning flashes up.
startOllama();
setInterval(() => {
  if (!document.hidden) checkHealth();
}, 10000);
