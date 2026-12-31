{
"use strict";

// ---- backend ---------------------------------------------------------------
// Inside the app, calls go to Rust. Opened in a plain browser (or with
// ?demo), the page runs on built-in sample data so it can be previewed.

const T = window.__TAURI__;
const DEMO = !T || location.search.includes("demo");

const demoBackend = () => {
  const now = Date.now();
  const iso = (ms) => new Date(now + ms).toISOString();
  const H = 3600e3;
  const win = (key, label, u, inMs) => ({ key, label, utilization: u, resetsAt: inMs == null ? null : iso(inMs) });
  const acct = (number, email, plan, h5, r5, d7, r7, extra = {}) => ({
    number, email, alias: null, plan, organization: null, active: false, disabled: false, status: "ok", switchable: true,
    fiveHour: win("five_hour", "5h", h5, r5), sevenDay: win("seven_day", "7d", d7, r7),
    windows: [win("five_hour", "5h", h5, r5), win("seven_day", "7d", d7, r7)], usageError: null, usageAgeSecs: 20, ...extra,
  });
  const accounts = [
    acct(1, "work@example.com", "Max 20x", 72, 1.67 * H, 41, 58 * H, { alias: "work" }),
    acct(2, "personal@example.com", "Pro", 12, 3.1 * H, 88, 22 * H),
    acct(3, "team@example.org", "Team", 0, null, 22, 104 * H, { alias: "dev", organization: "Example Org" }),
    acct(4, "old@example.net", "Pro", null, null, null, null, { status: "dead", switchable: false, fiveHour: null, sevenDay: null, windows: [], usageAgeSecs: null }),
  ];
  accounts[0].windows.push(win("model:fable", "Fable 7d", 15, 58 * H));
  let active = 1;
  let settings = { autoEnabled: true, strategy: "best", threshold: 90, weeklyThreshold: 97, cooldownSecs: 300, pollSecs: 180 };
  const log = [
    { at: now - 2 * 60e3, text: "Switched personal@example.com → work@example.com", by: "Auto-switch" },
    { at: now - 95 * 60e3, text: "Saved team@example.org as account 3", by: "You" },
    { at: now - 26 * H, text: "old@example.net needs to sign in again: its saved sign-in was refused", by: "Usage check" },
  ];
  const snap = () => ({
    accounts: accounts.map((a) => ({ ...a, active: a.number === active, switchable: a.status === "ok" && a.number !== active })),
    active, liveEmail: accounts.find((a) => a.number === active).email, liveUnsaved: false, settings, log, dataDir: "~/.claude-swap-backup",
  });
  const stopped = [];
  const demoDetails = {
    "demo-1": { firstPrompt: "People get stuck in a loop after signing in with an expired session. Find out why and fix it.", lastPrompt: "Good. Add a test for the expired case too.",
      lastReply: "The redirect kept the old session cookie, so the sign-in page sent people straight back. I now clear it first, and I'm adding a test that starts with an expired session.",
      lastStep: "Run the sign-in tests", asking: "Run the sign-in tests", branch: "fix/login-loop",
      subagents: [{ about: "Find every redirect", kind: "Explore", finished: true }, { about: "Check cookie rules", kind: "web-fetch", finished: true }] },
    "demo-2": { firstPrompt: "Move us to the latest version of the test runner.", lastReply: "The upgrade is in. Two tests use an option that is gone, so I'm rewriting them.", lastStep: "Edit: cart.test.js", branch: "test-runner" },
    "demo-3": { firstPrompt: "Let people export any report as CSV.", lastPrompt: "Use the same column order as the page.",
      lastReply: "The export button is on every report. I'm matching the column order now.", lastStep: "Edit: export.rs", branch: "csv-export",
      subagents: [{ about: "Find every report query", kind: "Explore", finished: false }, { about: "Check CSV quoting rules", kind: "web-fetch", finished: true }] },
    "demo-4": { firstPrompt: "Check our dependencies for updates and security fixes.", lastReply: "Three updates are safe to take. I'm reading the notes of the fourth.", lastStep: "Read: CHANGELOG.md" },
    "demo-5": { firstPrompt: "Draft the release notes for this month.", lastReply: "The draft is in notes/december.md. Tell me what to change.", lastStep: "Write: december.md" },
  };
  const wait = (ms) => new Promise((r) => setTimeout(r, ms));
  return {
    invoke: async (cmd, args = {}) => {
      await wait(120);
      switch (cmd) {
        case "snapshot": return snap();
        case "switch_to": {
          const from = active; active = args.number;
          const email = accounts.find((a) => a.number === active).email;
          log.unshift({ at: Date.now(), text: `Switched ${accounts.find((a) => a.number === from).email} → ${email}`, by: "You" });
          return { from, to: active, email, warning: null };
        }
        case "switch_best": return { from: active, to: (active = 3), email: "team@example.org", warning: null };
        case "set_settings": settings = { ...settings, ...args.settings }; return settings;
        case "set_disabled": accounts.find((a) => a.number === args.number).disabled = args.disabled; return null;
        case "set_alias": accounts.find((a) => a.number === args.number).alias = args.alias || null; return null;
        case "signin_start": await wait(500); return "https://claude.ai/oauth/authorize?code=true&client_id=demo&state=demo";
        case "signin_code": await wait(600); return 5;
        case "add_current": return 1;
        case "send_to_agent": await wait(1500); return true;
        case "stop_agent": stopped.push(args.pid); return null;
        case "list_agents": return { problem: null, agents: [
          { pid: 1, sessionId: "demo-1", name: "Fix login redirect loop", folder: "/home/me/web-shop", kind: "interactive", entrypoint: "claude-vscode", startedAt: now - 12 * 60e3, status: "waiting", statusSince: now - 2 * 60e3, waitingFor: "permission prompt", profile: null },
          { pid: 2, sessionId: "demo-2", name: "Upgrade test runner", folder: "/home/me/web-shop", kind: "interactive", entrypoint: "cli", startedAt: now - 8 * 60e3, status: "busy", statusSince: now - 60e3, waitingFor: null, profile: "personal@example.com" },
          { pid: 3, sessionId: "demo-3", name: "Add CSV export to reports", folder: "/home/me/billing-api", kind: "interactive", entrypoint: "claude-vscode", startedAt: now - 34 * 60e3, status: "busy", statusSince: now - 6 * 60e3, waitingFor: null, profile: null },
          { pid: 4, sessionId: "demo-4", name: "Nightly dependency check", folder: "/home/me/infra", kind: "background", entrypoint: "cli", startedAt: now - 65 * 60e3, status: "busy", statusSince: now - 14 * 60e3, waitingFor: null, profile: null },
          { pid: 5, sessionId: "demo-5", name: "Draft release notes", folder: "/home/me/docs-site", kind: "interactive", entrypoint: "cli", startedAt: now - 3.1 * H, status: "idle", statusSince: now - H, waitingFor: null, profile: null },
        ].filter((a) => !stopped.includes(a.pid)) };
        case "agent_details": return { model: "claude-opus-5-6", branch: "main", subagents: [], ...demoDetails[args.id] };
        case "open_terminal":
        case "open_vscode": return accounts.find((a) => a.number === args.number).email;
        case "pick_folder": return args.start || "~/projects/demo";
        default: return null;
      }
    },
    listen: async () => () => {},
  };
};

const backend = DEMO ? demoBackend() : { invoke: T.core.invoke, listen: T.event.listen };
const call = (cmd, args) => backend.invoke(cmd, args);

// ---- helpers ---------------------------------------------------------------

const esc = (v) => String(v ?? "").replace(/[&<>"']/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" })[c]);
const $ = (sel) => document.querySelector(sel);
const pct = (w) => (w && w.utilization != null ? Math.round(w.utilization) : null);
const color = (u) => (u == null ? "var(--line-2)" : u >= 90 ? "var(--hot)" : u >= 70 ? "var(--amber)" : "var(--blue)");
const icon = {
  term: '<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M5 8l4 4-4 4M12 17h7"/></svg>',
  code: '<img src="vscode.svg" alt="" width="18" height="18">',
  more: '<svg viewBox="0 0 24 24" aria-hidden="true"><circle cx="5" cy="12" r="1.2"/><circle cx="12" cy="12" r="1.2"/><circle cx="19" cy="12" r="1.2"/></svg>',
  plus: '<svg viewBox="0 0 24 24" width="16" height="16" aria-hidden="true" style="fill:none;stroke:currentColor;stroke-width:2.4"><path d="M12 5v14M5 12h14"/></svg>',
};

function until(iso) {
  if (!iso) return null;
  const ms = new Date(iso).getTime() - Date.now();
  if (!(ms > 0)) return "now";
  const m = Math.round(ms / 60e3);
  if (m < 60) return `in ${m} m`;
  const h = Math.floor(m / 60);
  if (h < 24) return `in ${h} h ${String(m % 60).padStart(2, "0")} m`;
  return new Date(iso).toLocaleString(undefined, { weekday: "short", hour: "2-digit", minute: "2-digit" });
}

function ago(ms) {
  const s = Math.round((Date.now() - ms) / 1000);
  if (s < 60) return "just now";
  if (s < 3600) return `${Math.round(s / 60)} min ago`;
  const d = new Date(ms);
  const today = new Date();
  if (d.toDateString() === today.toDateString()) return d.toLocaleTimeString(undefined, { hour: "2-digit", minute: "2-digit" });
  return d.toLocaleDateString(undefined, { month: "short", day: "numeric" }) + " " + d.toLocaleTimeString(undefined, { hour: "2-digit", minute: "2-digit" });
}

let toastTimer;
function toast(text, isError = false) {
  const t = $("#toast");
  t.textContent = text;
  // In the agents view the message box is in the usual corner.
  t.className = "toast" + (isError ? " err" : "") + (view === "agents" ? " up" : "");
  t.hidden = false;
  clearTimeout(toastTimer);
  toastTimer = setTimeout(() => (t.hidden = true), isError ? 7000 : 4000);
}

async function act(promise, done) {
  try {
    const r = await promise;
    if (done) toast(typeof done === "function" ? done(r) : done);
    await refresh(false);
    return r;
  } catch (e) {
    toast(String(e), true);
    await refresh(false);
    return undefined;
  }
}

// ---- state -----------------------------------------------------------------

let snap = null;
let view = "accounts";
let openMenu = null;

async function refresh(collect) {
  try {
    snap = await call("snapshot", { collect });
  } catch (e) {
    toast(String(e), true);
  }
  render();
}

function setView() {
  const v = location.hash.replace("#", "");
  view = ["accounts", "auto", "agents", "sessions"].includes(v) ? v : "accounts";
  document.querySelectorAll(".side a").forEach((a) => a.classList.toggle("on", a.dataset.view === view));
  openMenu = null;
  render();
  if (view === "agents") loadAgents();
}

// ---- views -----------------------------------------------------------------

function sideStatus() {
  const s = snap?.settings;
  if (!s) return "";
  return s.autoEnabled
    ? `<b><span class="dot"></span>Auto-switch on</b><div style="margin-top:4px">${s.strategy === "best" ? "Most quota left" : "Weekly first"}, switches at ${Math.round(s.threshold)}%.</div>`
    : `<b><span class="dot off"></span>Auto-switch off</b><div style="margin-top:4px">You switch by hand.</div>`;
}

function usageRow(w, label) {
  const u = pct(w);
  return `<div class="urow"><span>${esc(label)}</span><div class="bar"><i style="width:${u ?? 0}%;background:${color(u)}"></i></div><b>${u == null ? "–" : u + "%"}</b></div>`;
}

function tagFor(a) {
  if (a.status === "dead") return ["warn", "Sign in again"];
  if (a.status === "no-login") return ["warn", "No sign-in"];
  if (a.active) return ["active", "Active"];
  if (a.disabled) return ["muted", "Paused"];
  if (a.status === "inference-only") return ["muted", "No usage data"];
  const peak = Math.max(pct(a.fiveHour) ?? 0, pct(a.sevenDay) ?? 0);
  return peak >= 85 ? ["near", "Near limit"] : ["ready", "Ready"];
}

function card(a) {
  const [tagClass, tagText] = tagFor(a);
  const metaBits = [`Account ${a.number}`, a.plan, a.alias && `“${a.alias}”`, a.organization].filter(Boolean).map(esc).join(" · ");
  const resets = [a.fiveHour?.resetsAt && `5h resets ${until(a.fiveHour.resetsAt)}`, a.sevenDay?.resetsAt && `7d resets ${until(a.sevenDay.resetsAt)}`].filter(Boolean).join(" · ");
  let body = "";
  if (a.status === "dead") {
    body = `<p class="box">The saved sign-in stopped working. Sign in again to bring this account back.</p>`;
  } else if (a.status === "inference-only") {
    body = `<p class="box muted-box">This is a setup token: it runs Claude Code but can't read usage, so auto-switch leaves it alone.</p>`;
  } else if (a.windows.length) {
    body = `<div style="display:flex;flex-direction:column;gap:8px">${a.windows.map((w) => usageRow(w, w.label)).join("")}${resets ? `<div class="meta">${esc(resets)}</div>` : ""}</div>`;
  } else {
    body = `<p class="box muted-box">${esc(a.usageError ? "No reading: " + a.usageError : "Checking usage…")}</p>`;
  }
  let main;
  if (a.status === "dead" || a.status === "no-login") main = `<button class="btn warn" data-act="signin">Sign in again</button>`;
  else if (a.active) main = `<span class="inuse">In use</span>`;
  else main = `<button class="btn primary" data-act="switch" data-n="${a.number}" ${a.switchable ? "" : "disabled"}>Switch</button>`;
  const menu = openMenu === a.number
    ? `<div class="menu-list" role="menu">
        <button role="menuitem" data-act="rename" data-n="${a.number}">Rename…</button>
        <button role="menuitem" data-act="pause" data-n="${a.number}">${a.disabled ? "Put back in rotation" : "Leave out of auto-switch"}</button>
        <button role="menuitem" data-act="remove" data-n="${a.number}" ${a.active ? "disabled" : ""}>Remove…</button>
      </div>` : "";
  return `<article class="card${a.active ? " active" : ""}">
    <div class="head"><div><div class="email">${esc(a.email)}</div><div class="meta">${metaBits}</div></div><span class="tag ${tagClass}">${tagText}</span></div>
    ${body}
    <div class="foot">${main}
      <button class="icon-btn" data-act="term" data-n="${a.number}" aria-label="Open Claude Code as ${esc(a.email)}" title="Open Claude Code in a terminal as this account">${icon.term}</button>
      <button class="icon-btn" data-act="vscode" data-n="${a.number}" aria-label="Open VS Code as ${esc(a.email)}" title="Open a VS Code window as this account">${icon.code}</button>
      <div class="menu"><button class="icon-btn" data-act="menu" data-n="${a.number}" aria-label="More for ${esc(a.email)}" aria-expanded="${openMenu === a.number}">${icon.more}</button>${menu}</div>
    </div>
  </article>`;
}

function hero(a, s) {
  const h5 = pct(a.fiveHour), d7 = pct(a.sevenDay);
  const chips = [`Account ${a.number}`, a.plan, a.alias && `“${a.alias}”`].filter(Boolean).map((c) => `<span class="chip">${esc(c)}</span>`).join("");
  const block = (label, w, u, mark) => `<div>
      <div class="wline"><span class="label">${label}</span><span class="label">${w?.resetsAt ? "resets " + esc(until(w.resetsAt)) : ""}</span></div>
      <div class="big">${u == null ? "–" : u + "%"}</div>
      <div class="hbar"><i style="width:${u ?? 0}%;background:${color(u)}"></i>${mark != null ? `<span class="mark" style="left:${mark}%"></span>` : ""}</div>
      <div class="hint">${mark != null ? `White mark: auto-switch line, ${Math.round(mark)}%` : a.usageError ? esc(a.usageError) : a.usageAgeSecs != null ? `Updated ${a.usageAgeSecs < 60 ? a.usageAgeSecs + " s" : Math.round(a.usageAgeSecs / 60) + " min"} ago` : ""}</div>
    </div>`;
  return `<section class="hero" aria-label="Active account">
    <div><div class="label">Claude Code is using</div><div class="who">${esc(a.email)}</div><div class="chips">${chips}</div></div>
    ${block("5-hour window", a.fiveHour, h5, s.autoEnabled ? s.threshold : null)}
    ${block("7-day window", a.sevenDay, d7, s.autoEnabled ? s.weeklyThreshold : null)}
  </section>`;
}

function logTable(entries) {
  if (!entries.length) return `<p class="meta">Nothing yet. Switches and sign-ins show up here.</p>`;
  return `<div class="scroll"><table><thead><tr><th>When</th><th>What happened</th><th>By</th></tr></thead><tbody>${entries
    .slice(0, 8)
    .map((e) => `<tr><td class="t">${esc(ago(e.at))}</td><td>${esc(e.text)}</td><td class="t">${esc(e.by)}</td></tr>`)
    .join("")}</tbody></table></div>`;
}

function viewAccounts() {
  const s = snap.settings;
  const active = snap.accounts.find((a) => a.active);
  const others = snap.accounts.filter((a) => a.windows.length).length > 1;
  const top = `<header class="top"><div><h1>Accounts</h1><p class="sub">Claude Code and the VS Code extension use the active account. Switch any time; you don't need to restart.</p></div>
    <div class="row">${others ? `<button class="btn" data-act="best">Switch to most quota left</button>` : ""}<button class="btn primary" data-act="add">${icon.plus}Add account</button></div></header>`;
  const unsaved = snap.liveUnsaved
    ? `<div class="notice"><span>Claude Code is signed in to <b>${esc(snap.liveEmail)}</b>, which isn't saved yet.</span><button class="btn primary" data-act="save-current">Save it</button></div>` : "";
  if (!snap.accounts.length) {
    return top + unsaved + `<section class="panel empty"><h2>Add your first account</h2>
      <p class="sub" style="margin:0 auto 18px">Save the account Claude Code is signed in to now, then sign in to the others. claude-swap keeps each sign-in and swaps them for you.</p>
      <div class="row" style="justify-content:center"><button class="btn primary" data-act="save-current">Save the current login</button><button class="btn" data-act="add">Sign in to another account</button></div></section>`;
  }
  const notSaved = !active && !snap.liveUnsaved && snap.liveEmail == null
    ? `<div class="notice warn">Claude Code is signed out. Pick an account below to sign it in.</div>` : "";
  return top + unsaved + notSaved + (active ? hero(active, s) : "") +
    `<section aria-label="All accounts"><h2>All accounts</h2><div class="grid">${snap.accounts.map(card).join("")}</div></section>
     <section class="panel"><h2>Recent activity</h2>${logTable(snap.log)}</section>`;
}

function viewAuto() {
  const s = snap.settings;
  const strategies = [
    ["best", "Most quota left", "When the active account reaches its line, move to the account with the most room."],
    ["weekly-first", "Weekly first", "Move to the account whose weekly window resets soonest, so weekly quota isn't wasted."],
  ];
  const slider = (id, label, value, min, max, hint) => `<div class="field">
    <div class="wline"><label for="${id}">${label}</label><b id="${id}-v">${Math.round(value)}%</b></div>
    <input id="${id}" type="range" min="${min}" max="${max}" step="1" value="${Math.round(value)}">
    <div class="meta">${hint}</div></div>`;
  const select = (id, label, value, options) => `<div class="field"><label for="${id}" style="display:block;margin-bottom:4px">${label}</label>
    <select id="${id}">${options.map(([v, t]) => `<option value="${v}" ${v === value ? "selected" : ""}>${t}</option>`).join("")}</select></div>`;
  return `<header class="top"><div><h1>Auto-switch</h1><p class="sub">claude-swap watches usage and moves Claude Code to another account before the active one hits its limit. It's safe while Claude Code is working.</p></div>
      <div class="row"><span style="font-weight:600">${s.autoEnabled ? "On" : "Off"}</span><button class="switch big-switch" role="switch" aria-checked="${s.autoEnabled}" aria-label="Auto-switch" data-act="auto-toggle"></button></div></header>
    <div class="cols">
      <section class="panel"><h2>Where to go next</h2>${strategies
        .map(([id, name, desc]) => `<button class="opt ${s.strategy === id ? "on" : ""}" data-act="strategy" data-v="${id}" aria-pressed="${s.strategy === id}"><span class="radio"></span><span><b>${name}</b><small>${desc}</small></span></button>`)
        .join("")}${nowLine(s)}</section>
      <section class="panel"><h2>When to switch</h2>
        ${slider("th", "5-hour line", s.threshold, 40, 99, "Leave the active account when its 5-hour window reaches this.")}
        ${slider("wk", "Weekly line", s.weeklyThreshold, 40, 100, "Weekly and per-model windows can run higher before switching.")}
        <div style="display:grid;grid-template-columns:repeat(2,minmax(0,1fr));gap:12px">
          ${select("cool", "Wait after a switch", String(s.cooldownSecs), [["120", "2 minutes"], ["300", "5 minutes"], ["600", "10 minutes"], ["1800", "30 minutes"]])}
          ${select("poll", "Check every", String(s.pollSecs), [["180", "3 minutes"], ["300", "5 minutes"], ["600", "10 minutes"], ["900", "15 minutes"]])}
        </div>
        <p class="meta">Checking more often gets usage checks rate-limited. Near a switch line, the active account is checked every minute for a short while.</p></section>
    </div>
    <section class="panel"><h2>Accounts in rotation</h2><p class="meta" style="margin:-4px 0 10px">An account left out keeps its sign-in, and you can still switch to it yourself.</p>
      <div class="scroll"><table><thead><tr><th>Account</th><th>Now</th><th style="text-align:right">In rotation</th></tr></thead><tbody>
      ${snap.accounts
        .map((a) => `<tr><td><b>${esc(a.email)}</b><div class="meta">Account ${a.number}${a.plan ? " · " + esc(a.plan) : ""}</div></td>
          <td class="t">${a.status === "dead" ? "sign in again" : `5h ${pct(a.fiveHour) ?? "–"}% · 7d ${pct(a.sevenDay) ?? "–"}%`}</td>
          <td style="text-align:right"><button class="switch" role="switch" aria-checked="${!a.disabled}" aria-label="Keep ${esc(a.email)} in rotation" data-act="rotate" data-n="${a.number}"></button></td></tr>`)
        .join("")}</tbody></table></div></section>
    <section class="log" aria-label="Activity">${snap.log.length ? snap.log.slice(0, 12).map((e) => `<div><span>${esc(ago(e.at))}</span>  ${esc(e.text)} <span>· ${esc(e.by)}</span></div>`).join("") : "<div><span>Nothing yet.</span></div>"}</section>`;
}

function nowLine(s) {
  const active = snap.accounts.find((a) => a.active);
  if (!active) return "";
  const peak = (a) => Math.max(pct(a.fiveHour) ?? 0, ...a.windows.filter((w) => w.key !== "five_hour").map((w) => pct(w) ?? 0));
  const room = snap.accounts
    .filter((a) => !a.active && !a.disabled && a.status === "ok" && a.windows.length && (pct(a.fiveHour) ?? 0) < s.threshold - 5 && peak(a) < s.weeklyThreshold - 5)
    .sort((a, b) => (s.strategy === "best" ? peak(a) - peak(b) : new Date(a.sevenDay?.resetsAt || 8.64e15) - new Date(b.sevenDay?.resetsAt || 8.64e15)))[0];
  const h5 = pct(active.fiveHour);
  const next = room ? `it would move to <b>${esc(room.email)}</b>` : "no other account has room right now";
  return `<div class="notice" style="margin-top:6px;display:block"><b>Right now</b><div class="meta" style="margin-top:2px">${esc(active.email)} is at ${h5 ?? "–"}% of its 5-hour window. At ${Math.round(s.threshold)}%, ${next}.</div></div>`;
}

function viewSessions() {
  const usable = snap.accounts.filter((a) => a.status === "ok" || a.status === "inference-only");
  return `<header class="top"><div><h1>Sessions</h1><p class="sub">Run two accounts at once. A session opens Claude Code in a new terminal, or a VS Code window, as the account you pick. Everything else stays on the active account. What is already running is under <a href="#agents">Agents</a>.</p></div></header>
    <section class="panel">
      <div class="cols" style="gap:14px;align-items:end">
        <div class="field" style="margin:0"><label for="s-acct" style="display:block;margin-bottom:4px">Account</label>
          <select id="s-acct">${usable.map((a) => `<option value="${a.number}">${esc(a.email)}${a.active ? " (active)" : ""}</option>`).join("")}</select></div>
        <div class="field" style="margin:0"><label for="s-dir" style="display:block;margin-bottom:4px">Folder</label>
          <div class="row" style="gap:8px;flex-wrap:nowrap"><input id="s-dir" type="text" placeholder="Your home folder" value="${esc(localStorageGet("cswap.folder") || "")}" style="flex:1;min-width:0">
          <button class="btn" data-act="browse">Browse…</button></div></div>
      </div>
      <div class="row" style="margin-top:14px"><button class="btn primary" data-act="session" ${usable.length ? "" : "disabled"}>Open Claude Code in a terminal</button>
        <button class="btn" data-act="session-code" ${usable.length ? "" : "disabled"}>Open VS Code</button></div>
    </section>
    <section class="panel"><h2>How it works</h2>
      <ul style="margin:0;padding-left:20px;color:var(--mute)">
        <li>Each account gets its own Claude Code profile, so its sign-in never touches your main one.</li>
        <li>Picking the active account just opens plain Claude Code.</li>
        <li>VS Code for another account runs as a separate VS Code with its own windows. It shares your extensions and starts with a copy of your settings.</li>
        <li>If a session renews its sign-in, claude-swap takes the newer one back before it uses that account again.</li>
      </ul></section>`;
}

let agents = null; // the ones the app knows of
let agentsError = null; // why it couldn't ask for them just now
let agentsBusy = null; // the request that is running
let agentFilter = "all";
let openAgent = null; // the key of the agent in the side panel
let agentInfo = null; // its details; undefined while loading, null when it has none
let agentInfoError = null;
let agentInfoBusy = null; // the key its details are being asked for
let subsOpen = false; // the panel's subagents are unfolded
const drafts = {}; // key -> the text typed for it and not sent yet, its name, and whether sending it failed
const sent = {}; // key -> the message it was sent and hasn't read yet, and when
let sendingTo = null;
const stopping = new Set(); // the keys of those being stopped: they end on purpose, so their text isn't offered

// One session can run in two places at once, so its id alone doesn't tell
// which: the process does.
const agentKey = (a) => `${a.pid}-${a.sessionId ?? ""}`;
const pickedAgent = () => (openAgent && agents?.find((a) => agentKey(a) === openAgent)) || null;
const soundOn = () => localStorageGet("cswap.agentSound") !== "off";
const narrow = () => matchMedia("(max-width: 760px)").matches;

/** Two quiet, rising notes. */
function chime() {
  try {
    const ctx = new AudioContext();
    ctx.resume();
    [[659.25, 0], [880, 0.16]].forEach(([pitch, wait], i, notes) => {
      const at = ctx.currentTime + 0.05 + wait;
      const note = ctx.createOscillator(), volume = ctx.createGain();
      note.frequency.value = pitch;
      volume.gain.setValueAtTime(0, at);
      volume.gain.linearRampToValueAtTime(0.08, at + 0.02);
      volume.gain.exponentialRampToValueAtTime(0.0001, at + 0.7);
      note.connect(volume).connect(ctx.destination);
      note.start(at);
      note.stop(at + 0.75);
      if (i === notes.length - 1) note.onended = () => ctx.close();
    });
  } catch {} // no sound output
}

/** Ask what is running, and redraw what shows it. One request at a time;
 *  with `fresh`, one that starts after whatever is running now. */
async function loadAgents(fresh) {
  if (agentsBusy) {
    if (!fresh) return;
    await agentsBusy;
    return loadAgents(true);
  }
  let done;
  agentsBusy = new Promise((ok) => { done = ok; });
  try {
    takeAgents(await call("list_agents"));
  } catch (e) {
    agentsError = String(e);
  } finally {
    agentsBusy = null;
    done();
  }
  showAgents();
}

function takeAgents(seen) {
  agents = seen.agents;
  agentsError = seen.problem;
}

/** Redraw what shows the agents, after a new list or an error. */
function showAgents() {
  const ended = openAgent && !pickedAgent();
  if (ended) openAgent = null;
  const waiting = (agents || []).filter((a) => a.status === "waiting").length;
  const badge = $("#agents-badge");
  badge.hidden = !waiting;
  badge.textContent = waiting;
  badge.setAttribute("aria-label", `${waiting} need you`);
  if (view !== "agents") return;
  // The panel of one that has ended goes even while the window is hidden: what
  // is typed in it would belong to no agent.
  if (!dialog.open && (ended || !document.hidden)) render();
  if (document.hidden) return;
  offerDraft();
  loadAgentInfo();
}

/** Show what was typed for an agent that is gone since, so it isn't lost. The
 *  text is kept until the person closes this: a request that ends meanwhile can
 *  close it too, or put its own dialog here. */
function offerDraft() {
  if (dialog.open || agentsError) return;
  const key = Object.keys(drafts).find((k) => k !== sendingTo && !stopping.has(k) && !agents.some((a) => agentKey(a) === k));
  if (!key) return;
  const { text, name, tried } = drafts[key];
  if (!text.trim()) { delete drafts[key]; return; }
  showDialog(`<div class="dlg"><h2>Your message to “${esc(name || "Unnamed session")}” ${tried ? "may not have arrived" : "wasn't sent"}</h2>
    <p style="margin:0">That session isn't in the list any more. Copy the message if you still need it.</p>
    <div class="unsent" id="unsent" data-v="${esc(key)}" tabindex="0" role="region" aria-label="Your message">${esc(text)}</div>
    <div class="end"><button class="btn" data-act="close">Close</button><button class="btn primary" data-act="copy-unsent">Copy message</button></div></div>`);
}

/** The person is done with the text that is shown. */
function dropDraft() {
  if (dialog.open) delete drafts[$("#unsent")?.dataset.v];
}

/** Ask about the picked agent, apart from the list so neither waits. */
async function loadAgentInfo() {
  const a = pickedAgent();
  const key = openAgent;
  if (!a || agentInfoBusy === key) return;
  agentInfoBusy = key;
  let info = null, error = null;
  try { info = await call("agent_details", { id: a.sessionId, since: a.startedAt ?? null }); } catch (e) { error = String(e); }
  if (agentInfoBusy === key) agentInfoBusy = null;
  if (key !== openAgent) return; // another one was picked meanwhile
  agentInfo = info;
  agentInfoError = error;
  if (sent[key] && info?.lastMessageAt >= sent[key].at) delete sent[key];
  if (view === "agents" && !dialog.open) render();
}

function closeAgent() {
  const key = openAgent;
  openAgent = null;
  render();
  const row = document.getElementById(`a-${key}`);
  row?.focus({ preventScroll: true });
  if (narrow()) row?.scrollIntoView({ block: "center" });
}

function pickAgent(key) {
  if (openAgent === key) return closeAgent();
  openAgent = key;
  agentInfo = undefined;
  agentInfoError = null;
  subsOpen = false;
  render();
  // In a narrow window the panel is below the list.
  if (narrow()) $(".about")?.scrollIntoView();
  loadAgentInfo();
}

const agentStates = { waiting: ["warn", "Needs you"], busy: ["active", "Working"], idle: ["muted", "Idle"] };
const waitingFor = (a) => ({ "permission prompt": "needs your approval", "input needed": "has a question for you" }[a.waitingFor] || (a.waitingFor ? `waiting for: ${a.waitingFor}` : "waiting for your answer"));
// One the person opened, such as /cost. It counts as idle, but reads no message until the menu is closed.
const menuOpen = (a) => a.waitingFor === "dialog open";
const agentPlace = (a) => (a.kind === "background" ? "In the background" : { cli: "Terminal", "claude-vscode": "VS Code" }[a.entrypoint]);
const subagentKinds = { Explore: "Searches the code", Plan: "Plans the work", "web-fetch": "Reads web pages", "general-purpose": "General helper", fork: "Copy of this agent" };

// The robot looks around while it works and blinks now and then when idle; a
// hand waves when the agent needs an answer.
const agentIcons = {
  busy: `<svg class="bot-busy" width="13" height="13" viewBox="0 0 13 13" aria-hidden="true"><rect x="1" y="4" width="11" height="8" rx="2.4"/><path d="M6.5 4V1.4"/><g class="bot-look"><path class="bot-eyes" d="M4.6 7.4v1.5M8.4 7.4v1.5"/></g></svg>`,
  idle: `<svg class="bot-idle" width="15" height="14" viewBox="0 0 15 14" aria-hidden="true"><path d="M7.5 3V1.2"/><rect x="1" y="3" width="13" height="10" rx="3.2"/><g class="bot-eyes"><rect x="4.2" y="6" width="2" height="4" rx="1"/><rect x="8.8" y="6" width="2" height="4" rx="1"/></g></svg>`,
  waiting: `<svg class="hand" width="12" height="14" viewBox="0 0 12 14" aria-hidden="true"><path class="fingers" d="M3.6 8V3.4M5.6 7V1.6M7.6 7V2.1M9.6 8V3.8M3.7 9.8 1.4 7.6"/><path d="M2.9 7h7.4v2.6a3.6 3.6 0 0 1-3.7 3.6c-1.7 0-2.6-.7-3.7-2.4z"/></svg>`,
};

function agentTag(a) {
  const [cls, label] = agentStates[a.status] || ["muted", a.status || "Running"];
  return `<span class="tag state ${cls}">${agentIcons[a.status] || ""}${esc(label)}</span>`;
}

function lasted(ms) {
  const min = Math.max(0, Math.floor((Date.now() - ms) / 60e3));
  if (min < 60) return min < 1 ? "under 1m" : `${min}m`;
  const h = Math.floor(min / 60);
  return h < 24 ? `${h}h ${min % 60}m` : `${Math.floor(h / 24)}d ${h % 24}h`;
}

/** How long it has been in its state, or else since when it is open. */
function agentTime(a) {
  if (a.status && a.statusSince != null) return `for ${lasted(a.statusSince)}`;
  return a.startedAt != null ? `open ${lasted(a.startedAt)}` : "";
}

function agentPanel(a) {
  const d = agentInfo;
  const item = (label, text, wide) => (text ? `<div${wide ? ' class="wide"' : ""}><dt>${label}</dt><dd>${esc(text)}</dd></div>` : "");
  const facts = `<dl>${item("Folder", a.folder, true)}${item("Account", a.profile, true)}${item("Where", agentPlace(a))}${item("Opened", a.startedAt != null && `${lasted(a.startedAt)} ago`)}${item("Branch", d?.branch)}${item("Model", d?.model)}</dl>`;
  const mine = sent[openAgent] ? item("You sent this, and it hasn't read it yet. If it stays here, the agent may be asking you to approve it.", sent[openAgent].text, true) : "";
  let about = "";
  if (agentInfoError) about = `<p class="meta">${esc(agentInfoError)}</p>`;
  else if (d === undefined) about = `<p class="meta"><span class="spin"></span></p>`;
  else if (!d || !(d.firstPrompt || d.lastReply)) about = mine ? `<dl>${mine}</dl>` : `<p class="meta">Nothing has been said in this session yet.</p>`;
  else about = `<dl>${item("Started with", d.firstPrompt, true)}${item("Latest request", d.lastPrompt, true)}${mine}${item("Latest reply", d.lastReply, true)}${item("Last step", d.lastStep, true)}</dl>`;
  const subs = d?.subagents || [];
  const shown = subs.slice(0, 6);
  const live = subs.filter((s) => !s.finished).length;
  const list = `<ul class="subs">${shown.map((s) => `<li><div><b>${esc(s.about)}</b>${s.kind && s.kind !== s.about ? `<div class="meta">${esc(subagentKinds[s.kind] || s.kind)}</div>` : ""}</div><span class="${s.finished ? "meta" : "live"}">${s.finished ? "Finished" : "Working"}</span></li>`).join("")}</ul>${subs.length > shown.length ? `<p class="meta">and ${subs.length - shown.length} more</p>` : ""}`;
  const subagents = subs.length
    ? `<div><button class="fold" id="agent-subs" data-act="agent-subs" aria-expanded="${subsOpen}"><b>Subagents</b><span class="meta">${subs.length}${live ? ` · ${live} working` : ""}</span><span class="fold-end">${subsOpen ? "Hide" : "Show"}<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M6 15l6-6 6 6"/></svg></span></button>${subsOpen ? list : ""}</div>` : "";
  const name = esc(a.name || "Unnamed session");
  return `<section class="panel about" id="p-${esc(openAgent)}" aria-label="${name}">
    <div class="about-head"><div>${agentTag(a)}<h2>${name}</h2></div>
      <button class="icon-btn" id="agent-close" data-act="agent-close" aria-label="Close details"><svg viewBox="0 0 24 24" aria-hidden="true"><path d="M6 6l12 12M18 6L6 18"/></svg><span>Back to list</span></button></div>
    <div class="about-body" tabindex="0" role="region" aria-label="Details">${askNotice(a, d)}${facts}${about}${subagents}</div>
    ${messageBox(a)}
  </section>`;
}

/** What a waiting agent wants, and where to answer it. */
function askNotice(a, d) {
  if (a.status !== "waiting") return "";
  const asks = a.waitingFor === "permission prompt";
  const what = a.waitingFor === "input needed" ? "It has a question for you" : !asks ? `It is ${waitingFor(a)}` : d?.asking ? `It wants your permission: ${d.asking}` : "It needs your approval";
  const where = { cli: "in its terminal", "claude-vscode": "in its VS Code window" }[a.kind !== "background" && a.entrypoint] || "in Claude Code";
  return `<div class="notice warn"><div><b>${esc(what)}</b><div>Answer it ${where}.</div></div></div>`;
}

function messageBox(a) {
  const busy = sendingTo === openAgent;
  const quota = `a little of ${a.profile ? `${a.profile}'s` : "the active account's"} quota`;
  const note = `${a.status === "waiting" ? "This can't answer what it is asking" : menuOpen(a) ? "A menu is open in it, so it reads this once that is closed" : "It can't approve permissions or run slash commands"}. It arrives as a message from another Claude session and uses ${quota}.`;
  return `<div class="msg"><label for="agent-msg">Send a message</label>
    <p class="meta" id="agent-msg-note">${esc(note)}</p>
    <textarea id="agent-msg" rows="2" maxlength="4000" placeholder="${a.status === "waiting" ? "What should it do after that?" : "What should it do next?"}" aria-describedby="agent-msg-note" ${busy ? "readonly" : ""}></textarea>
    <div class="msg-foot"><button class="btn danger" id="agent-stop" data-act="agent-stop">Stop agent</button>
      <button class="btn primary" id="agent-send" data-act="agent-send" ${sendingTo ? "disabled" : ""}>${busy ? '<span class="spin"></span> Sending…' : "Send"}</button></div></div>`;
}

async function sendMessage() {
  const a = pickedAgent();
  const key = openAgent;
  const text = (drafts[key]?.text || "").trim();
  if (!a || sendingTo) return;
  if (!text) { toast("Write a message first.", true); $("#agent-msg")?.focus(); return; }
  const at = Date.now(); // this message is sent later than this, and those before it were sent sooner
  sendingTo = key;
  render();
  const exact = await act(call("send_to_agent", { pid: a.pid, id: a.sessionId, text }), (same) =>
    !same ? "Message sent, but the wording may have changed on the way."
    : a.status === "waiting" ? "Message sent. The agent reads it once you have answered it."
    : menuOpen(a) ? "Message sent. The agent reads it once its menu is closed." : "Message sent.");
  sendingTo = null;
  if (exact !== undefined) {
    sent[key] = { text, at };
    delete drafts[key];
    if (openAgent === key && $("#agent-msg")) $("#agent-msg").value = "";
  } else if (drafts[key]) {
    drafts[key].tried = true;
  }
  if (view === "agents") {
    render();
    if (openAgent === key && [document.body, $("#agent-send")].includes(document.activeElement)) $("#agent-msg")?.focus({ preventScroll: true });
  }
  loadAgents(true);
}

function stopDialog(a) {
  showDialog(`<div class="dlg"><h2>Stop “${esc(a.name || "Unnamed session")}”?</h2>
    <p style="margin:0">${a.status === "idle" ? "It closes right away." : "It stops right away, in the middle of what it is doing."} The conversation is kept, so you can resume it later in Claude Code.</p>
    <div class="end"><button class="btn" data-act="close">Cancel</button><button class="btn warn" data-act="agent-stop-go" data-n="${a.pid}" data-v="${esc(a.sessionId)}">Stop agent</button></div></div>`);
}

function viewAgents() {
  const top = `<header class="top"><div><h1>Agents</h1><p class="sub">Every Claude Code session running on this computer, and what it is doing now.</p></div>
    <div class="row"><span style="font-weight:600">Sound when done</span><button class="switch" id="agent-sound" role="switch" aria-checked="${soundOn()}" aria-label="Play a soft sound when an agent finishes" data-act="agent-sound"></button></div></header>`;
  const problem = `<div id="agents-problem">${agentsError ? `<div class="notice warn">${esc(agentsError)}${agents?.length ? " This is the last list that arrived." : ""}</div>` : ""}</div>`;
  if (!agents) return top + problem + (agentsError ? "" : `<p class="meta" style="display:flex;gap:10px;align-items:center"><span class="spin"></span>Looking for agents…</p>`);
  if (!agents.length) return top + problem + (agentsError ? "" : `<section class="panel empty"><h2>No agents running</h2><p class="sub" style="margin:0 auto">Start Claude Code in a terminal or VS Code and it shows up here.</p></section>`);
  const filters = [["all", "All"], ...Object.entries(agentStates).map(([k, [, label]]) => [k, label])]
    .map(([k, label]) => `<button class="filter" id="f-${k}" data-act="agent-filter" data-v="${k}" aria-pressed="${agentFilter === k}">${label} ${k === "all" ? agents.length : agents.filter((a) => a.status === k).length}</button>`).join("");
  const rows = agents.filter((a) => agentFilter === "all" || a.status === agentFilter).map((a) => {
    const folder = a.folder.split(/[\\/]/).filter(Boolean).pop() || a.folder;
    const notes = [folder, a.status === "waiting" ? waitingFor(a) : menuOpen(a) && "a menu is open", a.kind === "background" && "in the background", a.profile && `as ${a.profile}`].filter(Boolean).join(" · ");
    const key = esc(agentKey(a));
    return `<li id="r-${key}"><button class="agent" id="a-${key}" aria-pressed="${agentKey(a) === openAgent}" ${a.sessionId ? `data-act="agent-open" data-v="${key}"` : "disabled"}>
      <span><b>${esc(a.name || "Unnamed session")}</b><span class="meta">${esc(notes)}</span></span><span class="agent-end">${agentTag(a)}<span class="meta">${esc(agentTime(a))}</span></span></button></li>`;
  }).join("");
  const picked = pickedAgent();
  return top + problem + `<div class="row" role="group" aria-label="Filter by state">${filters}</div>
    <div class="agents${picked ? " split" : ""}"><ul>${rows || `<li class="meta" id="r-none">No agents in this state right now.</li>`}</ul>${picked ? agentPanel(picked) : ""}</div>`;
}

/** Ask for a folder, starting at the last one used. Null when cancelled. */
async function pickFolder() {
  try {
    const folder = await call("pick_folder", { start: localStorageGet("cswap.folder") || null });
    if (folder) localStorageSet("cswap.folder", folder);
    return folder || null;
  } catch (e) {
    toast(String(e), true);
    return null;
  }
}

const opened = { open_terminal: (e) => `Opened Claude Code as ${e}.`, open_vscode: (e) => `Opened VS Code as ${e}.` };

function localStorageGet(k) { try { return localStorage.getItem(k); } catch { return null; } }
function localStorageSet(k, v) { try { localStorage.setItem(k, v); } catch {} }

let drawnAgents = false; // the page shows the agents view

function render() {
  $("#side-status").innerHTML = sideStatus();
  const main = $("#main");
  if (!snap) {
    main.innerHTML = `<p class="meta" style="display:flex;gap:10px;align-items:center"><span class="spin"></span>Loading your accounts…</p>`;
    drawnAgents = false;
    return;
  }
  const html = view === "auto" ? viewAuto() : view === "agents" ? viewAgents() : view === "sessions" ? viewSessions() : viewAccounts();
  const focused = document.activeElement?.id;
  if (view === "agents" && drawnAgents) {
    const next = document.createElement("main");
    next.innerHTML = html;
    morph(main, next);
  } else {
    main.innerHTML = html;
  }
  drawnAgents = view === "agents";
  const box = $("#agent-msg");
  if (box && !box.value) box.value = drafts[openAgent]?.text || "";
  if (focused && document.activeElement?.id !== focused) document.getElementById(focused)?.focus({ preventScroll: true });
}

/** Make the children of `from` like those of `to`, touching only what differs.
 *  The agents view redraws every few seconds: what is typed, selected or
 *  scrolled in it stays as it is. */
function morph(from, to) {
  const next = [...to.childNodes];
  const old = [...from.childNodes];
  next.forEach((n, i) => {
    const o = old[i];
    if (!o) return from.append(n);
    if (o.nodeName !== n.nodeName || o.id !== n.id) return o.replaceWith(n);
    if (o.nodeType !== Node.ELEMENT_NODE) { if (o.data !== n.data) o.data = n.data; return; }
    for (const { name } of [...o.attributes]) if (!n.hasAttribute(name)) o.removeAttribute(name);
    for (const { name, value } of n.attributes) if (o.getAttribute(name) !== value) o.setAttribute(name, value);
    if (o.nodeName !== "TEXTAREA") morph(o, n);
  });
  old.slice(next.length).forEach((o) => o.remove());
}

// ---- dialogs ---------------------------------------------------------------

const dialog = $("#dialog");
function showDialog(html) {
  dialog.innerHTML = html;
  if (!dialog.open) dialog.showModal();
}
function closeDialog() {
  if (dialog.open) dialog.close();
}
dialog.addEventListener("close", () => {
  if (signinRunning) { call("signin_cancel"); signinRunning = false; }
  if (view === "agents") showAgents(); // it wasn't redrawn behind the dialog
});

let signinRunning = false;
let addTab = "signin";
let signinLink = null;

function addDialog() {
  const tabs = `<div class="tabs"><button data-act="tab" data-v="signin" class="${addTab === "signin" ? "on" : ""}">Sign in to another account</button><button data-act="tab" data-v="current" class="${addTab === "current" ? "on" : ""}">Save the current login</button></div>`;
  let body;
  if (addTab === "signin") {
    body = `<ol class="steps">
      <li><span class="num">1</span><div style="flex:1"><b>Open the sign-in page in a private window</b>
        <div class="meta">A normal window already signed in to claude.ai would sign in that same account again.</div>
        ${signinLink
          ? `<div class="link" id="link">${esc(signinLink)}</div><div class="row" style="margin-top:8px"><button class="btn primary" data-act="copy-link">Copy link</button><button class="btn" data-act="open-link">Open in browser</button></div>`
          : `<div class="row" style="margin-top:8px"><button class="btn primary" data-act="signin-start" ${signinRunning ? "disabled" : ""}>${signinRunning ? '<span class="spin"></span> Starting Claude Code…' : "Get sign-in link"}</button></div>`}
      </div></li>
      <li><span class="num">2</span><div style="flex:1"><label for="code"><b>Paste the code the page shows</b></label>
        <input id="code" type="text" autocomplete="off" spellcheck="false" placeholder="Paste code" style="margin-top:8px" ${signinLink ? "" : "disabled"}></div></li>
      <li><span class="num">3</span><div style="flex:1"><label for="alias"><b>Short name</b> <span class="meta">(optional)</span></label>
        <input id="alias" type="text" placeholder="e.g. work" style="margin-top:8px"></div></li>
    </ol>
    <div class="end"><button class="btn" data-act="close">Cancel</button><button class="btn primary" data-act="signin-finish" ${signinLink ? "" : "disabled"}>Add account</button></div>`;
  } else {
    const who = snap?.liveEmail;
    body = who
      ? `<div class="panel" style="border:1px solid var(--line);padding:14px 16px"><b>${esc(who)}</b><div class="meta">Signed in to Claude Code on this computer${snap.liveUnsaved ? " · not saved yet" : " · already saved"}</div></div>
         <div><label for="alias"><b>Short name</b> <span class="meta">(optional)</span></label><input id="alias" type="text" placeholder="e.g. work" style="margin-top:8px"></div>
         <p class="meta" style="margin:0">Don't sign out inside Claude Code to switch accounts: signing out can cancel the saved sign-in of the account you leave. Use “Sign in to another account” instead.</p>
         <div class="end"><button class="btn" data-act="close">Cancel</button><button class="btn primary" data-act="save-current-go">Save</button></div>`
      : `<p class="box">Claude Code isn't signed in on this computer. Use “Sign in to another account”.</p><div class="end"><button class="btn" data-act="close">Close</button></div>`;
  }
  showDialog(`<div class="dlg"><div><h2>Add an account</h2><p class="sub">The account you're using stays active.</p></div>${tabs}${body}</div>`);
}

function renameDialog(a) {
  showDialog(`<form class="dlg" id="rename-form"><h2>Rename ${esc(a.email)}</h2>
    <div><label for="new-alias"><b>Short name</b></label><input id="new-alias" type="text" value="${esc(a.alias || "")}" style="margin-top:8px" data-n="${a.number}">
    <div class="meta" style="margin-top:6px">Letters, digits, - _ and . Leave empty to remove it.</div></div>
    <div class="end"><button type="button" class="btn" data-act="close">Cancel</button><button class="btn primary">Save</button></div></form>`);
  setTimeout(() => $("#new-alias")?.focus(), 0);
}

function removeDialog(a) {
  showDialog(`<div class="dlg"><h2>Remove ${esc(a.email)}?</h2>
    <p class="sub" style="margin:0">claude-swap forgets this account and deletes its saved sign-in. The account itself isn't touched, and you can add it again later.</p>
    <div class="end"><button class="btn" data-act="close">Keep it</button><button class="btn primary" data-act="remove-go" data-n="${a.number}" style="background:var(--hot);border-color:var(--hot)">Remove</button></div></div>`);
}

// ---- events ----------------------------------------------------------------

const byNumber = (n) => snap.accounts.find((a) => a.number === Number(n));

async function saveSettings(patch) {
  const next = { ...snap.settings, ...patch };
  snap.settings = next;
  render();
  await act(call("set_settings", { settings: next }));
}

document.addEventListener("click", async (ev) => {
  const el = ev.target.closest("[data-act]");
  if (!el) {
    if (openMenu !== null && !ev.target.closest(".menu")) { openMenu = null; render(); }
    return;
  }
  const n = el.dataset.n != null ? Number(el.dataset.n) : null;
  switch (el.dataset.act) {
    case "switch":
      el.disabled = true;
      el.innerHTML = '<span class="spin"></span>';
      await act(call("switch_to", { number: n }), (o) => `Switched to ${o.email}. Claude Code picks it up on its next request.` + (o.warning ? " " + o.warning : ""));
      break;
    case "best":
      el.disabled = true;
      await act(call("switch_best"), (o) => `Switched to ${o.email}, the account with the most room.`);
      break;
    case "add": addTab = "signin"; signinLink = null; addDialog(); break;
    case "save-current": addTab = "current"; addDialog(); break;
    case "tab": addTab = el.dataset.v; addDialog(); break;
    case "close":
      if (ev.detail > 1 && $("#unsent")) break; // a double click on the text before this one
      dropDraft();
      closeDialog();
      break;
    case "signin-start":
      signinRunning = true; addDialog();
      try { signinLink = await call("signin_start"); } catch (e) { signinRunning = false; toast(String(e), true); }
      addDialog();
      $("#code")?.focus();
      break;
    case "copy-link":
      try { await navigator.clipboard.writeText(signinLink); toast("Link copied. Open it in a private window."); } catch { toast("Select the link and copy it.", true); }
      break;
    case "open-link": act(call("open_link", { url: signinLink })); break;
    case "signin-finish": {
      const code = $("#code").value.trim();
      if (!code) { toast("Paste the code the sign-in page shows.", true); return; }
      el.disabled = true; el.innerHTML = '<span class="spin"></span> Signing in…';
      const alias = $("#alias").value;
      const slot = await act(call("signin_code", { code, alias }), (s) => `Added as account ${s}.`);
      signinRunning = false;
      if (slot !== undefined) { signinLink = null; closeDialog(); } else { el.disabled = false; el.textContent = "Add account"; }
      break;
    }
    case "save-current-go": {
      const alias = $("#alias").value;
      const slot = await act(call("add_current", { alias }), (s) => `Saved as account ${s}.`);
      if (slot !== undefined) closeDialog();
      break;
    }
    case "signin": addTab = "signin"; signinLink = null; addDialog(); break;
    case "term":
    case "vscode": {
      const folder = await pickFolder();
      if (!folder) break;
      const cmd = el.dataset.act === "term" ? "open_terminal" : "open_vscode";
      await act(call(cmd, { number: n, folder }), opened[cmd]);
      break;
    }
    case "agent-open": pickAgent(el.dataset.v); break;
    case "agent-close": closeAgent(); break;
    case "agent-sound": localStorageSet("cswap.agentSound", soundOn() ? "off" : "on"); render(); if (soundOn()) chime(); break;
    case "agent-subs":
      subsOpen = !subsOpen;
      render();
      // They open below what is on screen. In a narrow window the message box covers the end of the page.
      if (subsOpen) $("#agent-subs").parentElement.scrollIntoView({ block: narrow() ? "start" : "nearest" });
      break;
    case "copy-unsent":
      if (ev.detail > 1) break;
      try { await navigator.clipboard.writeText($("#unsent").textContent); dropDraft(); closeDialog(); toast("Message copied."); } catch { toast("Select the message and copy it.", true); }
      break;
    case "agent-send": await sendMessage(); break;
    case "agent-stop": { const a = pickedAgent(); if (a) stopDialog(a); break; }
    case "agent-stop-go": {
      const id = el.dataset.v, key = `${n}-${id}`, draft = drafts[key];
      stopping.add(key);
      el.disabled = true; el.innerHTML = '<span class="spin"></span> Stopping…';
      const stopped = await act(call("stop_agent", { pid: n, id }), "Agent stopped.");
      stopping.delete(key);
      if (stopped !== undefined && drafts[key] === draft) delete drafts[key]; // text typed since is offered
      if (dialog.contains(el)) closeDialog(); // another dialog may be open by now
      await loadAgents(true);
      if (view === "agents" && !dialog.open && document.activeElement === document.body) $("#f-all")?.focus({ preventScroll: true });
      break;
    }
    case "agent-filter": {
      agentFilter = el.dataset.v;
      const a = pickedAgent();
      if (a && agentFilter !== "all" && a.status !== agentFilter) openAgent = null; // its draft is kept
      render();
      break;
    }
    case "browse": {
      const folder = await pickFolder();
      if (folder) $("#s-dir").value = folder;
      break;
    }
    case "menu": openMenu = openMenu === n ? null : n; render(); break;
    case "rename": openMenu = null; render(); renameDialog(byNumber(n)); break;
    case "pause": { openMenu = null; const a = byNumber(n); await act(call("set_disabled", { number: n, disabled: !a.disabled })); break; }
    case "remove": openMenu = null; render(); removeDialog(byNumber(n)); break;
    case "remove-go": closeDialog(); await act(call("remove_account", { number: n }), "Account removed."); break;
    case "auto-toggle": await saveSettings({ autoEnabled: !snap.settings.autoEnabled }); break;
    case "strategy": await saveSettings({ strategy: el.dataset.v }); break;
    case "rotate": { const a = byNumber(n); await act(call("set_disabled", { number: n, disabled: !a.disabled })); break; }
    case "session":
    case "session-code": {
      const folder = $("#s-dir").value.trim();
      localStorageSet("cswap.folder", folder);
      const cmd = el.dataset.act === "session" ? "open_terminal" : "open_vscode";
      await act(call(cmd, { number: Number($("#s-acct").value), folder: folder || null }), opened[cmd]);
      break;
    }
  }
});

document.addEventListener("submit", async (ev) => {
  if (ev.target.id !== "rename-form") return;
  ev.preventDefault();
  const input = $("#new-alias");
  const ok = await act(call("set_alias", { number: Number(input.dataset.n), alias: input.value.trim() || null }), "Name saved.");
  if (ok !== undefined) closeDialog();
});

document.addEventListener("input", (ev) => {
  const id = ev.target.id;
  if (id === "agent-msg") drafts[openAgent] = { text: ev.target.value, name: pickedAgent()?.name };
  if (id === "th" || id === "wk") $(`#${id}-v`).textContent = ev.target.value + "%";
});

document.addEventListener("change", async (ev) => {
  const id = ev.target.id;
  if (id === "th") await saveSettings({ threshold: Number(ev.target.value) });
  if (id === "wk") await saveSettings({ weeklyThreshold: Number(ev.target.value) });
  if (id === "cool") await saveSettings({ cooldownSecs: Number(ev.target.value) });
  if (id === "poll") await saveSettings({ pollSecs: Number(ev.target.value) });
});

document.addEventListener("keydown", (ev) => {
  if (ev.key === "Enter" && (ev.metaKey || ev.ctrlKey) && ev.target.id === "agent-msg") { ev.preventDefault(); sendMessage(); }
  if (ev.key === "Escape" && !ev.repeat) dropDraft();
  if (ev.key === "Escape" && openMenu !== null) { openMenu = null; render(); }
  if (ev.key === "Enter" && ev.target.id === "code") document.querySelector('[data-act="signin-finish"]')?.click();
});

window.addEventListener("hashchange", setView);

backend.listen("changed", () => { if (!dialog.open && openMenu === null && !document.activeElement?.matches("input,select")) refresh(false); });
backend.listen("notice", (e) => toast(e.payload));
// An agent clicked in the tray; without a key, the whole list. It can open
// behind the window with unsent text, but not behind another dialog.
const inDialog = () => dialog.open && !$("#unsent");
backend.listen("open-agent", async ({ payload: key }) => {
  if (inDialog()) return;
  location.hash = "#agents";
  setView(); // the hash's own event comes later
  if (!key) return;
  if (!agents?.some((a) => agentKey(a) === key)) await loadAgents(true);
  if (openAgent === key || inDialog()) return;
  const agent = agents?.find((a) => agentKey(a) === key);
  if (!agent) return toast(agentsError || "This agent has already ended.", !!agentsError);
  if (!agent.sessionId) return; // the list doesn't open it either
  agentFilter = "all";
  pickAgent(key);
});

setView();
refresh(true);
setInterval(() => { if (!document.hidden) refresh(true); }, 30000);
// Often while the list is on screen. The app looks by itself too, less often
// but also while the window is closed, and sends what it saw.
if (view !== "agents") loadAgents();
setInterval(() => { if (!document.hidden && view === "agents") loadAgents(); }, 3000);
document.addEventListener("visibilitychange", () => { if (!document.hidden) loadAgents(); });
backend.listen("agents", ({ payload }) => { takeAgents(payload); showAgents(); });
backend.listen("agent-finished", () => { if (soundOn()) chime(); });
// The tray icon can't ask the system about this itself.
const lessMotion = matchMedia("(prefers-reduced-motion: reduce)");
const tellMotion = () => call("less_motion", { on: lessMotion.matches }).catch(() => {});
lessMotion.addEventListener("change", tellMotion);
tellMotion();
}
